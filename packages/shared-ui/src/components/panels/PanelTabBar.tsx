import { useRef } from "react";
import { Icon, type IconName } from "../Icons";

export interface PanelTabItem<T extends string> {
  id: T;
  /** 已本地化的标签文案 */
  label: string;
  icon?: IconName;
  /** 附加提示（如快捷键），拼进 title 显示 */
  hint?: string;
}

interface PanelTabBarProps<T extends string> {
  tabs: ReadonlyArray<PanelTabItem<T>>;
  activeTab: T | null;
  /** 语义激活（键盘导航与默认点击）；键盘移动到已激活 tab 也只会调用它 */
  onSelect: (tab: T) => void;
  /** 点击 tab 的独立回调（如"点击已激活 tab 收起面板"），不传时点击走 onSelect */
  onTabClick?: (tab: T) => void;
  /** 右侧关闭按钮回调；不传则不渲染 */
  onClose?: () => void;
  /** tablist 的 aria-label（已本地化） */
  ariaLabel: string;
  /** 受控面板内容容器 id（aria-controls 关联；tab 自身 id 也由它派生，保证唯一） */
  panelId: string;
  /** 关闭按钮的可访问名称（已本地化） */
  closeLabel?: string;
}

/**
 * 面板区 tab 栏（desktop 底部面板 / webui 底部面板共用）。
 *
 * 键盘可达性（ARIA tabs 自动激活模式）：roving tabindex——仅活动 tab
 * 在 Tab 序列里（无活动 tab 时第一个可达），方向键/Home/End 移动并激活，
 * Enter/Space 由原生 button 天然支持；aria-controls 关联面板内容容器。
 * 点击与键盘激活分开回调：键盘导航经过已激活 tab 不应触发"收起"类副作用。
 */
export function PanelTabBar<T extends string>({
  tabs,
  activeTab,
  onSelect,
  onTabClick,
  onClose,
  ariaLabel,
  panelId,
  closeLabel,
}: PanelTabBarProps<T>) {
  const tabRefs = useRef<Array<HTMLButtonElement | null>>([]);

  const focusTab = (index: number) => {
    const clamped = Math.max(0, Math.min(index, tabs.length - 1));
    tabRefs.current[clamped]?.focus();
  };

  const activateAt = (index: number) => {
    const tab = tabs[index];
    if (!tab) return;
    onSelect(tab.id);
    requestAnimationFrame(() => focusTab(index));
  };

  return (
    <div className="flex h-9 shrink-0 items-center border-b border-border bg-surface-2">
      <div
        role="tablist"
        aria-label={ariaLabel}
        className="flex min-w-0 flex-1 items-center self-stretch overflow-x-auto px-1"
      >
        {tabs.map((tab, index) => {
          const active = activeTab === tab.id;
          return (
            <button
              key={tab.id}
              ref={(element) => { tabRefs.current[index] = element; }}
              type="button"
              role="tab"
              id={`${panelId}-tab-${tab.id}`}
              aria-selected={active}
              aria-controls={panelId}
              tabIndex={active || (!activeTab && index === 0) ? 0 : -1}
              onClick={() => (onTabClick ? onTabClick(tab.id) : onSelect(tab.id))}
              onKeyDown={(event) => {
                if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
                event.preventDefault();
                if (event.key === "Home") { activateAt(0); return; }
                if (event.key === "End") { activateAt(tabs.length - 1); return; }
                activateAt((index + (event.key === "ArrowLeft" ? -1 : 1) + tabs.length) % tabs.length);
              }}
              title={tab.hint ? `${tab.label} (${tab.hint})` : tab.label}
              className={`relative flex h-full shrink-0 items-center gap-1.5 px-2.5 text-xs font-medium transition-colors ${
                active ? "text-content" : "text-muted hover:bg-surface-3 hover:text-content"
              }`}
            >
              {tab.icon && <Icon name={tab.icon} size={13} className={active ? "text-primary" : ""} />}
              <span>{tab.label}</span>
              {active && <span className="absolute inset-x-2 bottom-0 h-0.5 rounded-t bg-primary" />}
            </button>
          );
        })}
      </div>
      {onClose && (
        <button
          type="button"
          onClick={onClose}
          className="mx-1 grid h-7 w-7 shrink-0 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content"
          aria-label={closeLabel}
          title={closeLabel}
        >
          <Icon name="close" size={14} />
        </button>
      )}
    </div>
  );
}
