import { useEffect, useRef } from "react";

export interface ShortcutDefinition {
  /** 命令面板命令 id 复用它，如 "toggleSidebar"。 */
  id: string;
  /** 格式 "mod+b" / "mod+shift+p" / "escape"；mod = Ctrl 或 Cmd。 */
  keys: string;
  /** i18n key。 */
  labelKey: string;
}

interface ParsedKeys {
  mod: boolean;
  shift: boolean;
  alt: boolean;
  /** 已转小写的主键。 */
  key: string;
}

function parseKeys(keys: string): ParsedKeys {
  const parsed: ParsedKeys = { mod: false, shift: false, alt: false, key: "" };
  for (const part of keys.toLowerCase().split("+")) {
    const token = part.trim();
    if (token === "mod") parsed.mod = true;
    else if (token === "shift") parsed.shift = true;
    else if (token === "alt") parsed.alt = true;
    else if (token) parsed.key = token;
  }
  return parsed;
}

/**
 * mac（触屏板键盘平台）上 mod 匹配 metaKey，展示为 ⌘；其余平台匹配
 * ctrlKey，展示为 Ctrl。浏览器环境懒求值一次；SSR/jsdom 无平台信息时
 * 回退 Ctrl 口径（与历史行为一致）。
 */
function isApplePlatform(): boolean {
  if (typeof navigator === "undefined") return false;
  return /mac|iphone|ipad|ipod/i.test(navigator.platform || navigator.userAgent);
}
const IS_APPLE = /* @__PURE__ */ typeof window !== "undefined" ? isApplePlatform() : false;

/**
 * "mod+shift+p" → "Ctrl+Shift+P"（mac 上 "⌘⇧P"）。escape 显示为 "Esc"；
 * 单字符主键大写，其余多字符主键（如 "enter"）保持原样。
 * mod 在 mac 上显示 ⌘，shift 显示 ⇊，alt 显示 ⌥，与平台惯例一致。
 */
export function formatShortcut(keys: string): string {
  return keys
    .split("+")
    .map((part) => {
      const token = part.trim().toLowerCase();
      if (IS_APPLE) {
        if (token === "mod") return "⌘";
        if (token === "shift") return "⇧";
        if (token === "alt") return "⌥";
      } else {
        if (token === "mod") return "Ctrl";
        if (token === "shift") return "Shift";
        if (token === "alt") return "Alt";
      }
      if (token === "escape") return IS_APPLE ? "⎋" : "Esc";
      return token.length === 1 ? token.toUpperCase() : token;
    })
    .join(IS_APPLE ? "" : "+");
}

/** 匹配按键事件与 "mod+shift+p" 形式的快捷键声明；大小写不敏感。 */
export function matchShortcut(event: KeyboardEvent, keys: string): boolean {
  const { mod, shift, alt, key } = parseKeys(keys);
  if (mod !== (event.ctrlKey || event.metaKey)) return false;
  if (shift !== event.shiftKey) return false;
  if (alt !== event.altKey) return false;
  return event.key.toLowerCase() === key;
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
}

export interface UseKeyboardShortcutsOptions {
  enabled?: boolean;
}

/**
 * App 键盘监听与命令面板共用同一 ShortcutDefinition 数据源。
 * defs/handlers 用 ref 镜像（参考 useChatCore），变化时不会反复解绑监听。
 *
 * 输入框行为：input/textarea/select/contenteditable 聚焦时，带 mod 的快捷键
 * 仍然生效；裸键不拦截（避免吞掉正常输入），但 escape 单独豁免——模态关闭
 * 依赖它在任何焦点位置都能触发。
 */
export function useKeyboardShortcuts(
  defs: readonly ShortcutDefinition[],
  handlers: Record<string, () => void>,
  options: UseKeyboardShortcutsOptions = {},
): void {
  const defsRef = useRef(defs);
  defsRef.current = defs;
  const handlersRef = useRef(handlers);
  handlersRef.current = handlers;

  const enabled = options.enabled !== false;

  useEffect(() => {
    if (!enabled) return undefined;
    const onKeyDown = (event: KeyboardEvent) => {
      for (const def of defsRef.current) {
        if (!matchShortcut(event, def.keys)) continue;
        const handler = handlersRef.current[def.id];
        if (!handler) continue;
        if (isEditableTarget(event.target)) {
          const { mod, key } = parseKeys(def.keys);
          if (!mod && key !== "escape") continue;
        }
        event.preventDefault();
        handler();
        return;
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [enabled]);
}
