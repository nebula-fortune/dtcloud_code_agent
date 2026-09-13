import { Fragment, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Icon, type IconName } from "../Icons";

/** 设置区注册项：render 产出 section 内容，labelKey 供导航/标题展示。 */
export interface SettingsSection {
  id: string;
  /** i18n key，sections 模式作导航标签，flat 模式不渲染标签。 */
  labelKey: string;
  icon?: IconName;
  render: () => ReactNode;
}

export interface SettingsLayoutProps {
  sections: readonly SettingsSection[];
  /**
   * flat：按注册顺序依次渲染（与滚动列表式设置页一致，默认）；
   * sections：左侧纵向导航 + 右侧内容区，一次只显示一个 section。
   */
  mode?: "sections" | "flat";
  /** 面板标题 i18n key；缺省不渲染标题。 */
  titleKey?: string;
}

/**
 * 通用设置区骨架。flat 模式保持各端现有滚动列表体验；sections 模式提供
 * 纵向 section 导航（desktop 设置页接入用）。section 内容完全由调用方
 * render 决定（含自身的分隔线/标题），骨架只负责布局与导航。
 */
export function SettingsLayout({ sections, mode = "flat", titleKey }: SettingsLayoutProps) {
  const { t } = useTranslation();
  const [activeId, setActiveId] = useState(() => sections[0]?.id ?? "");
  const active = sections.find((section) => section.id === activeId) ?? sections[0];

  if (mode === "flat") {
    return (
      <div className="p-3">
        {titleKey && (
          <h3 className="mb-3 text-xs font-semibold uppercase tracking-wide text-content-3">{t(titleKey)}</h3>
        )}
        <div className="space-y-5">
          {sections.map((section) => (
            <Fragment key={section.id}>{section.render()}</Fragment>
          ))}
        </div>
      </div>
    );
  }

  return (
    <div className="flex h-full">
      <nav aria-label={titleKey ? t(titleKey) : undefined} className="w-36 shrink-0 space-y-0.5 border-r border-border-1 p-2">
        {sections.map((section) => (
          <button
            key={section.id}
            type="button"
            aria-current={active?.id === section.id ? "true" : undefined}
            onClick={() => setActiveId(section.id)}
            className={`flex w-full items-center gap-2 rounded px-2 py-1.5 text-left text-xs transition-colors ${
              active?.id === section.id
                ? "bg-surface-3 font-medium text-content-1"
                : "text-content-3 hover:bg-surface-2 hover:text-content-1"
            }`}
          >
            {section.icon && <Icon name={section.icon} size={14} className="shrink-0" />}
            <span className="min-w-0 flex-1 truncate">{t(section.labelKey)}</span>
          </button>
        ))}
      </nav>
      <div className="min-w-0 flex-1 overflow-y-auto p-3">
        {active?.render()}
      </div>
    </div>
  );
}
