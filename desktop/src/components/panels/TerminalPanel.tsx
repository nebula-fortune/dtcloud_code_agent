import { useState, useRef, useEffect, useCallback } from "react";
import { useTranslation } from "react-i18next";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import {
  tauriTerminalCreate,
  tauriTerminalWrite,
  tauriTerminalKill,
  onTerminalOutput,
} from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";

interface TerminalInstance {
  id: number;
  term: Terminal;
  fitAddon: FitAddon;
  element: HTMLDivElement;
}

export function TerminalPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [tabIds, setTabIds] = useState<number[]>([]);
  const [activeId, setActiveId] = useState<number | null>(null);

  const parentRef = useRef<HTMLDivElement>(null);
  const instancesRef = useRef<Map<number, TerminalInstance>>(new Map());
  const activeIdRef = useRef<number | null>(null);
  const mountedRef = useRef(false);
  const tabRefs = useRef<Map<number, HTMLDivElement>>(new Map());
  // createTerminal 刻意保持稳定引用（挂载 effect 依赖它，引用变化会杀掉全部终端重建），
  // t/toast 经 ref 取最新值：欢迎语跟随语言切换、错误提示跟随 Provider
  const tRef = useRef(t);
  useEffect(() => { tRef.current = t; });
  const toastRef = useRef(toast);
  useEffect(() => { toastRef.current = toast; });
  // 写入失败每个 PTY 只提示一次，避免每敲一个键都弹一条错误
  const writeFailedRef = useRef<Set<number>>(new Set());

  useEffect(() => {
    activeIdRef.current = activeId;
  }, [activeId]);

  const createTerminal = useCallback(() => {
    const parent = parentRef.current;
    if (!parent) return;

    // Hide all existing terminals
    instancesRef.current.forEach((inst) => {
      inst.element.style.display = "none";
    });

    // Create a dedicated container element for this terminal.
    // 初始 display:none —— 在 PTY id 拿到、登记进 instancesRef 并被设为活动前，
    // 避免用户快速连点 "+" 时多个新终端 DOM 同时可见导致文字叠加。
    const element = document.createElement("div");
    element.className = "absolute inset-0 p-1";
    element.style.display = "none";
    parent.appendChild(element);

    // 从 CSS 变量读取主题色，让终端跟随 light/dark 主题切换
    const cssVar = (name: string, fallback: string) => {
      const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
      return v || fallback;
    };
    const term = new Terminal({
      fontSize: 13,
      fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
      theme: {
        background: cssVar("--bg-base", "#111315"),
        foreground: cssVar("--text-primary", "#e6e9e9"),
        cursor: cssVar("--color-primary", "#49a58d"),
      },
      cursorBlink: true,
    });

    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(element);
    fitAddon.fit();
    term.writeln(`\x1b[36m${tRef.current("terminal.welcome")}\x1b[0m`);

    // Create PTY and wire up I/O once we have its id
    tauriTerminalCreate()
      .then((ptyId) => {
        if (!mountedRef.current || !parentRef.current) {
          term.dispose();
          element.remove();
          tauriTerminalKill(ptyId).catch(() => {});
          return;
        }
        term.onData((data) => {
          tauriTerminalWrite(ptyId, data).catch(() => {
            // PTY 已死时每次按键都会失败，只提示一次
            if (writeFailedRef.current.has(ptyId)) return;
            writeFailedRef.current.add(ptyId);
            toastRef.current(tRef.current("terminal.writeFailed"), "error");
          });
        });
        instancesRef.current.set(ptyId, { id: ptyId, term, fitAddon, element });
        setTabIds((prev) => [...prev, ptyId]);
        setActiveId(ptyId);
      })
      .catch((e: unknown) => {
        term.dispose();
        element.remove();
        // 创建失败此前静默（"+" 无响应），现在给出可见反馈
        toastRef.current(formatError(e, tRef.current("terminal.createFailed")), "error");
      });
  }, []);

  const closeTerminal = useCallback((id: number) => {
    const inst = instancesRef.current.get(id);
    if (!inst) return;
    inst.term.dispose();
    inst.element.remove();
    tauriTerminalKill(id).catch(() => {});
    instancesRef.current.delete(id);
    setTabIds((prev) => prev.filter((t) => t !== id));
    if (activeIdRef.current === id) {
      const remaining = [...instancesRef.current.keys()];
      const last = remaining[remaining.length - 1];
      setActiveId(last ?? null);
    }
  }, []);

  // Single global output listener routes data to the correct terminal by id
  useEffect(() => {
    mountedRef.current = true;
    // 捕获 Map 引用供 cleanup 使用（ref.current 在 cleanup 时可能已变，lint 要求拷局部变量）
    const instances = instancesRef.current;
    // cancelled 标志：onTerminalOutput 是 Promise，若组件在 resolve 前卸载，
    // 必须保证后续拿到的 unlisten 立刻被调用，避免监听器永久残留。
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    onTerminalOutput((data) => {
      const inst = instances.get(data.id);
      if (inst) {
        inst.term.write(data.data);
      }
    }).then((un) => {
      if (cancelled) {
        // 组件已卸载，立即取消监听
        un();
      } else {
        unlisten = un;
      }
    }).catch(() => {
      // 监听注册失败：忽略，不阻塞终端创建
    });

    // Spawn the initial terminal
    createTerminal();

    // Clean up all terminals + listener on unmount
    return () => {
      mountedRef.current = false;
      cancelled = true;
      unlisten?.();
      instances.forEach((inst) => {
        inst.term.dispose();
        inst.element.remove();
        tauriTerminalKill(inst.id).catch(() => {});
      });
      instances.clear();
    };
  }, [createTerminal]);

  // Show only the active terminal's container; refit when switching
  useEffect(() => {
    instancesRef.current.forEach((inst) => {
      inst.element.style.display = inst.id === activeId ? "block" : "none";
    });
    if (activeId == null) return;
    const inst = instancesRef.current.get(activeId);
    if (inst) {
      requestAnimationFrame(() => {
        try {
          inst.fitAddon.fit();
        } catch {
          // ignore fit errors
        }
      });
    }
  }, [activeId]);

  // Refit the active terminal when the panel itself resizes
  useEffect(() => {
    const parent = parentRef.current;
    if (!parent) return;
    const ro = new ResizeObserver(() => {
      const id = activeIdRef.current;
      if (id == null) return;
      const inst = instancesRef.current.get(id);
      if (inst) {
        try {
          inst.fitAddon.fit();
        } catch {
          // ignore fit errors
        }
      }
    });
    ro.observe(parent);
    return () => ro.disconnect();
  }, []);

  return (
    <div className="flex flex-col h-full">
      <div
        className="flex items-center gap-1 px-2 h-9 bg-surface-2 border-b border-border shrink-0"
        role="tablist"
        aria-label={t("terminal.openTerminals")}
      >
        {tabIds.map((id) => (
          <div
            key={id}
            ref={(element) => {
              if (element) tabRefs.current.set(id, element);
              else tabRefs.current.delete(id);
            }}
            onClick={() => setActiveId(id)}
            onKeyDown={(event) => {
              // ARIA tabs：方向键移动焦点；Enter/Space 激活（div 无原生按钮语义）
              if (event.key === "Enter" || event.key === " ") {
                event.preventDefault();
                setActiveId(id);
                return;
              }
              if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
              event.preventDefault();
              const index = tabIds.indexOf(id);
              const nextIndex = event.key === "Home"
                ? 0
                : event.key === "End"
                  ? tabIds.length - 1
                  : (index + (event.key === "ArrowLeft" ? -1 : 1) + tabIds.length) % tabIds.length;
              const nextId = tabIds[nextIndex];
              if (nextId === undefined) return;
              setActiveId(nextId);
              requestAnimationFrame(() => tabRefs.current.get(nextId)?.focus());
            }}
            className={`flex items-center gap-1.5 px-2 h-7 rounded text-xs cursor-pointer select-none ${
              activeId === id
                ? "bg-base text-content"
                : "text-muted hover:bg-surface-3 hover:text-content"
            }`}
            role="tab"
            aria-selected={activeId === id}
            tabIndex={activeId === id ? 0 : -1}
          >
            <span>{t("terminal.tabLabel", { id })}</span>
            <Tooltip content={t("terminal.close")}>
              <button
                onClick={(e) => {
                  e.stopPropagation();
                  closeTerminal(id);
                }}
                className="text-muted hover:text-danger leading-none"
                aria-label={t("terminal.close")}
              >
                ×
              </button>
            </Tooltip>
          </div>
        ))}
        <Tooltip content={t("terminal.newTerminal")}>
          <button
            onClick={() => createTerminal()}
            className="flex items-center justify-center w-7 h-7 rounded text-muted hover:bg-surface-3 hover:text-content text-base"
            aria-label={t("terminal.newTerminal")}
          >
            +
          </button>
        </Tooltip>
      </div>

      <div ref={parentRef} className="relative flex-1 min-h-0 bg-base overflow-hidden" />
    </div>
  );
}
