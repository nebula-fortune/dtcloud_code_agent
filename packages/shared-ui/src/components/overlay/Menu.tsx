import { useLayoutEffect, useRef, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import { Icon, type IconName } from "../Icons";
import { useAnchoredOverlay, type AnchorSide } from "./anchoredOverlay";
import { usePrefersReducedMotion } from "../../hooks/usePrefersReducedMotion";

/** typeahead 缓冲的空闲重置窗口 */
const TYPEAHEAD_RESET_MS = 1000;

interface TypeaheadState {
  buffer: string;
  typedAt: number;
}

export interface MenuItem {
  id: string;
  /** 调用方已本地化。 */
  label: string;
  icon?: IconName;
  danger?: boolean;
  disabled?: boolean;
  /** 行尾内容（如已添加的 ✓ 标记），渲染在 label 右侧。 */
  trailing?: ReactNode;
  type?: "item";
}

/** 分隔线成员：role="separator"，不参与键盘导航。 */
export interface MenuSeparator {
  type: "separator";
}

export type MenuEntry = MenuItem | MenuSeparator;

function isSeparator(entry: MenuEntry): entry is MenuSeparator {
  return entry.type === "separator";
}

export interface MenuProps {
  open: boolean;
  onClose: () => void;
  /** 右键菜单：光标坐标定位。与 anchorRef 二选一。 */
  anchorPoint?: { x: number; y: number };
  /** 下拉菜单：按钮锚定。与 anchorPoint 二选一。 */
  anchorRef?: RefObject<HTMLElement | null>;
  /** anchorRef 模式对齐；默认 bottom-start。 */
  anchorSide?: AnchorSide;
  items: readonly MenuEntry[];
  /** 选择后回调；菜单随后自动关闭（调用方经 onClose 收 open）。 */
  onSelect: (id: string) => void;
  /** aria-label。 */
  label?: string;
}

const ITEM_SELECTOR = '[role="menuitem"]:not(:disabled)';

/**
 * 菜单原语：portal + fixed 定位 + 视口 clamp，role=menu/menuitem。
 * 打开时焦点进首个可用项；↑↓/Home/End 循环导航；Enter/Space（原生 button
 * 行为）选择并自动关闭；Esc / 外点 / 滚动关闭。z-index 用 token dropdown 档。
 */
export function Menu({
  open,
  onClose,
  anchorPoint,
  anchorRef,
  anchorSide = "bottom-start",
  items,
  onSelect,
  label,
}: MenuProps) {
  const reduced = usePrefersReducedMotion();
  const menuRef = useRef<HTMLDivElement>(null);
  // typeahead 状态：buffer 累积连续字符，空闲超过 TYPEAHEAD_RESET_MS 清空。
  // ref 而非 state：打字只影响焦点，不应触发重渲染。
  const typeaheadRef = useRef<TypeaheadState>({ buffer: "", typedAt: 0 });
  const { position, entered } = useAnchoredOverlay({
    open,
    onClose,
    containerRef: menuRef,
    anchorPoint,
    anchorRef,
    anchorSide,
  });

  // 打开时焦点进首个可用菜单项
  useLayoutEffect(() => {
    if (open) menuRef.current?.querySelector<HTMLElement>(ITEM_SELECTOR)?.focus();
  }, [open]);

  if (!open) return null;

  const onKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
      const menuItems = Array.from(menuRef.current?.querySelectorAll<HTMLElement>(ITEM_SELECTOR) ?? []);
      if (menuItems.length === 0) return;
      const currentIndex = menuItems.indexOf(document.activeElement as HTMLElement);
      const nextIndex = event.key === "Home"
        ? 0
        : event.key === "End"
          ? menuItems.length - 1
          : event.key === "ArrowDown"
            ? (currentIndex + 1) % menuItems.length
            : (currentIndex - 1 + menuItems.length) % menuItems.length;
      event.preventDefault();
      menuItems[nextIndex]?.focus();
      return;
    }
    // typeahead（WAI-ARIA APG 语义）：可见字符跳到下一个以该前缀开头的
    // 可用项；从当前项之后环形查找。重复按同一字符 = 单字符循环（按“r r r”
    // 在 r 开头的项间跳，而不是匹配“rr”）；不同字符延伸前缀（“rem”→Remove）。
    // 1s 空闲后缓冲清空；无可匹配项时保留焦点不动。
    if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
      const menuItems = Array.from(menuRef.current?.querySelectorAll<HTMLElement>(ITEM_SELECTOR) ?? []);
      if (menuItems.length === 0) return;
      const now = Date.now();
      const char = event.key.toLowerCase();
      const stale = now - typeaheadRef.current.typedAt > TYPEAHEAD_RESET_MS;
      // 重复同一字符：退回单字符（循环语义）；新字符：延伸前缀
      const repeating = !stale && typeaheadRef.current.buffer === char.repeat(typeaheadRef.current.buffer.length);
      const buffer = stale
        ? char
        : repeating
          ? char
          : typeaheadRef.current.buffer + char;
      typeaheadRef.current = { buffer, typedAt: now };
      const currentIndex = menuItems.indexOf(document.activeElement as HTMLElement);
      // 单字符从当前项之后环形扫描（循环语义）；多字符前缀先检查当前项
      //（当前项仍匹配则不动，与 VS Code/APG 一致），不匹配再环形找。
      const start = buffer.length > 1 ? 0 : 1;
      for (let step = start; step <= menuItems.length; step += 1) {
        const candidate = menuItems[(currentIndex + step) % menuItems.length];
        if ((candidate?.textContent ?? "").trim().toLowerCase().startsWith(buffer)) {
          if (step > 0) {
            event.preventDefault();
            candidate?.focus();
          }
          break;
        }
      }
    }
  };

  return createPortal(
    <div
      ref={menuRef}
      role="menu"
      aria-label={label}
      className="fixed z-dropdown min-w-40 rounded-md border border-border-1 bg-surface py-1 text-content-1 shadow-md"
      style={{
        left: position?.left ?? 0,
        top: position?.top ?? 0,
        opacity: entered && position ? 1 : 0,
        transition: reduced ? "none" : "opacity var(--duration-fast) var(--ease-enter)",
      }}
      onKeyDown={onKeyDown}
    >
      {items.map((item, index) =>
        isSeparator(item) ? (
          <div key={`separator-${index}`} role="separator" className="my-1 border-t border-border-1" />
        ) : (
          <button
            key={item.id}
            type="button"
            role="menuitem"
            disabled={item.disabled}
            onClick={() => {
              onSelect(item.id);
              onClose();
            }}
            className={`flex w-full items-center gap-2 px-3 py-1.5 text-left text-sm hover:bg-surface-2 disabled:opacity-50 ${
              item.danger ? "text-danger" : "text-content-2"
            }`}
          >
            {item.icon && <Icon name={item.icon} size={14} className="shrink-0" />}
            <span className="min-w-0 flex-1 truncate">{item.label}</span>
            {item.trailing && <span className="ml-auto shrink-0">{item.trailing}</span>}
          </button>
        ),
      )}
    </div>,
    document.body,
  );
}
