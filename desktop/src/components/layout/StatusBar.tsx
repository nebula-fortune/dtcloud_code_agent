import { useState, useEffect } from "react";
import { tauriGitInfo, tauriGetProjectPath } from "../../lib/tauri";
import type { AppMode } from "../../types";

interface StatusBarProps {
  mode: AppMode;
}

export function StatusBar({ mode }: StatusBarProps) {
  const [branch, setBranch] = useState("");
  const [projectDir, setProjectDir] = useState("");
  const modeColor = mode === "build" ? "var(--color-success)" : "var(--color-warning)";
  const modeLabel = mode === "build" ? "Build" : "Plan";

  useEffect(() => {
    const refresh = async () => {
      try {
        const info = await tauriGitInfo().catch(() => ({ branch: "", commits: [] }));
        setBranch((info as any).branch || "");
        const cwd = await tauriGetProjectPath().catch(() => "");
        setProjectDir(cwd);
      } catch {}
    };
    refresh();
    const timer = setInterval(refresh, 5000);
    return () => clearInterval(timer);
  }, []);

  return (
    <footer className="flex items-center gap-4 px-4 h-7 bg-surface-2 border-t border-border text-xs text-muted shrink-0">
      <span className="flex items-center gap-1.5">
        <span
          className="inline-block w-2 h-2 rounded-full"
          style={{ background: modeColor, boxShadow: `0 0 6px ${modeColor}` }}
        />
        <span className="text-content-2">{modeLabel}</span>
      </span>
      {branch && (
        <span className="flex items-center gap-1">
          <span>⎇</span>
          <span>{branch}</span>
        </span>
      )}
      {projectDir && <span className="truncate hidden sm:inline">{projectDir}</span>}
    </footer>
  );
}
