import { useRef, useEffect } from "react";
import { Terminal } from "xterm";
import { FitAddon } from "xterm-addon-fit";
import "xterm/css/xterm.css";
import {
  tauriTerminalCreate,
  tauriTerminalWrite,
  tauriTerminalResize,
  tauriTerminalKill,
  onTerminalOutput,
} from "../../lib/tauri";

export function TerminalPanel() {
  const containerRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const termIdRef = useRef<number | null>(null);

  useEffect(() => {
    if (!containerRef.current || termRef.current) return;

    const term = new Terminal({
      fontSize: 13,
      fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
      theme: {
        background: "#0f0f1a",
        foreground: "#e8e6f0",
        cursor: "#71639e",
      },
      cursorBlink: true,
    });

    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(containerRef.current);
    fitAddon.fit();
    termRef.current = term;

    term.writeln("\x1b[36mDTCloud Terminal\x1b[0m");

    // Create PTY
    tauriTerminalCreate().then(async (id) => {
      termIdRef.current = id;

      // Listen for output
      const unlisten = await onTerminalOutput((data) => {
        if (data.id === id) {
          term.write(data.data);
        }
      });

      // Forward user input
      const disposable = term.onData((data) => {
        tauriTerminalWrite(id, data).catch(() => {});
      });

      // Handle resize
      const resizeDisposable = term.onResize(({ cols, rows }) => {
        tauriTerminalResize(id, cols, rows).catch(() => {});
      });

      // Cleanup on unmount
      return () => {
        unlisten();
        disposable.dispose();
        resizeDisposable.dispose();
        tauriTerminalKill(id).catch(() => {});
      };
    });

    // Container resize observer
    const resizeObserver = new ResizeObserver(() => {
      fitAddon.fit();
    });
    resizeObserver.observe(containerRef.current);

    return () => {
      resizeObserver.disconnect();
      if (termIdRef.current) {
        tauriTerminalKill(termIdRef.current).catch(() => {});
      }
      term.dispose();
      termRef.current = null;
    };
  }, []);

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <span className="text-xs font-semibold uppercase tracking-wide text-muted">终端</span>
      </div>
      <div ref={containerRef} className="flex-1 min-h-0 bg-base p-1" />
    </div>
  );
}
