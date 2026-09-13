import { Fragment, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Icon, type IconName } from "../Icons";

/** 设置区注册项：render 产出 section 内容，labelKey 供导航/标题展示。 */
export interface SettingsSection {
  id: string;
  /** i18n key，sections 模式作导航标签，flat 模式不渲染标签。 */
  labelKey: string;
  icon?: IconName;
  /** sections 模式下内容区顶部的副标题 i18n key（可选）。 */
  descriptionKey?: string;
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
 * 通用设置区骨架。flat 模式保持各端现有滚动列表体验；sections 模式是宽版
 * 设置页（SettingsModal 或大面板）：左导航右内容，内容区限宽居中。
 * section 内容完全由调用方 render 决定（含自身的分隔线），骨架只负责布局与导航。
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
    <div className="flex h-full min-h-0">
      <nav
        aria-label={titleKey ? t(titleKey) : undefined}
        className="w-44 shrink-0 space-y-0.5 overflow-y-auto border-r border-border-1 bg-surface-2/40 p-3"
      >
        {sections.map((section) => {
          const isActive = active?.id === section.id;
          return (
            <button
              key={section.id}
              type="button"
              aria-current={isActive ? "true" : undefined}
              onClick={() => setActiveId(section.id)}
              className={`relative flex w-full items-center gap-2.5 rounded-md px-3 py-2 text-left text-sm transition-colors ${
                isActive
                  ? "bg-surface-3 font-medium text-content-1"
                  : "text-content-3 hover:bg-surface-2 hover:text-content-1"
              }`}
            >
              {isActive && (
                <span
                  aria-hidden="true"
                  className="absolute left-0 top-1/2 h-4 w-0.5 -translate-y-1/2 rounded-full bg-primary"
                />
              )}
              {section.icon && <Icon name={section.icon} size={15} className="shrink-0" />}
              <span className="min-w-0 flex-1 truncate">{t(section.labelKey)}</span>
            </button>
          );
        })}
      </nav>
      <div className="min-w-0 flex-1 overflow-y-auto">
        <div className="mx-auto max-w-2xl px-8 py-6">
          {active && (
            <header className="mb-5">
              <h2 className="text-lg font-semibold text-content-1">{t(active.labelKey)}</h2>
              {active.descriptionKey && (
                <p className="mt-1 text-xs text-content-4">{t(active.descriptionKey)}</p>
              )}
            </header>
          )}
          {active?.render()}
        </div>
      </div>
    </div>
  );
}
