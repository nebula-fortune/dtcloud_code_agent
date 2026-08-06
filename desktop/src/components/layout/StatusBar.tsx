import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { tauriGitInfo, tauriGetProjectPath } from "../../lib/tauri";
import type { AppMode } from "../../types";

interface StatusBarProps {
  mode: AppMode;
}

export function StatusBar({ mode }: StatusBarProps) {
  const { t } = useTranslation();
  const [branch, setBranch] = useState("");
  const [projectDir, setProjectDir] = useState("");
  const modeColor = mode === "build" ? "var(--color-success)" : "var(--color-warning)";
  const modeLabel = mode === "build" ? t("app.mode.build") : t("app.mode.plan");

  useEffect(() => {
    // projectDir 在会话期间几乎不变，只在挂载时拉一次，避免每 5s 重复 IPC
    tauriGetProjectPath().catch(() => "").then(setProjectDir);

    // branch 轮询：每 10s 一次（statusbar 只显示分支名，无需高频）
    const refreshBranch = async () => {
      try {
        const info = await tauriGitInfo().catch(() => ({ branch: "", commits: [] }));
        setBranch(info.branch || "");
      } catch {}
    };
    refreshBranch();
    let timer: ReturnType<typeof setInterval> | null = setInterval(refreshBranch, 10000);
    // 窗口失焦时暂停轮询，避免不可见时持续唤起 git 子进程（省电/CPU）
    const onVisibility = () => {
      if (document.hidden) {
        if (timer) { clearInterval(timer); timer = null; }
      } else if (!timer) {
        refreshBranch();
        timer = setInterval(refreshBranch, 10000);
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      if (timer) clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisibility);
    };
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
