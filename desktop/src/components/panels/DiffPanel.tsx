import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { tauriGitStatus, tauriGitDiff } from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "../common/Icons";
import type { GitFile } from "../../types";

interface DiffPanelProps {
  preferredPaths?: string[];
}

export function DiffPanel({ preferredPaths = [] }: DiffPanelProps) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [changes, setChanges] = useState<GitFile[]>([]);
  const [selectedFile, setSelectedFile] = useState<string | null>(null);
  const [diff, setDiff] = useState("");

  const load = async () => {
    try {
      const status = await tauriGitStatus();
      setChanges(status.files);
      // 首次加载或当前选中文件已不在变更列表里时，选第一个；不再读闭包里的 selectedFile
      setSelectedFile((cur) => {
        if (status.files.length === 0) return null;
        const stillExists = cur && status.files.some((f) => f.path === cur);
        if (stillExists) return cur;
        return status.files.find((file) => preferredPaths.includes(file.path))?.path
          ?? status.files[0]?.path
          ?? null;
      });
      if (status.files.length === 0) setDiff("");
    } catch (e) {
      toast(formatError(e, t("error.loadFailed")), "error");
    }
  };

  // eslint-disable-next-line react-hooks/exhaustive-deps -- mount-only: 仅在挂载时加载一次
  useEffect(() => { load(); }, []);

  useEffect(() => {
    if (!selectedFile) return;
    tauriGitDiff(selectedFile).then(setDiff).catch(() => setDiff(""));
  }, [selectedFile]);

  const getStatusColor = (status: string) => {
    switch (status) {
      case "M": return "var(--color-warning)";
      case "A": return "var(--color-success)";
      case "D": return "var(--color-danger)";
      default: return "var(--text-muted)";
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="diff" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("diff.title")}</span>
        <button onClick={load} aria-label={t("git.refresh")} title={t("git.refresh")} className="ml-auto text-muted hover:text-content">
          <Icon name="refresh" size={14} />
        </button>
      </div>

      <div className="flex flex-1 min-h-0">
        {/* File list */}
        <div className="w-56 border-r border-border overflow-y-auto">
          {changes.map((file) => (
            <div key={file.path}
              role="button"
              tabIndex={0}
              aria-pressed={selectedFile === file.path}
              onClick={() => setSelectedFile(file.path)}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  setSelectedFile(file.path);
                }
              }}
              className={`flex items-center gap-2 px-3 py-1.5 cursor-pointer text-sm outline-none focus-visible:bg-surface-3 ${selectedFile === file.path ? "bg-surface-3 border-l-2 border-primary" : "hover:bg-surface-2"}`}>
              <span className="font-mono text-xs w-4 shrink-0" style={{ color: getStatusColor(file.status) }}>{file.status}</span>
              <span className="truncate text-content-2">{file.path}</span>
            </div>
          ))}
          {changes.length === 0 && (
            <p className="px-3 py-4 text-xs text-muted text-center">{t("diff.noChanges")}</p>
          )}
        </div>

        {/* Diff content */}
        <div className="flex-1 overflow-auto bg-base">
          {diff ? (
            <pre className="p-2 text-xs font-mono whitespace-pre">
              {diff.split("\n").map((line, i) => (
                <div key={`${i}:${line.slice(0, 16)}`} className={
                  line.startsWith("+") ? "text-success" :
                  line.startsWith("-") ? "" :
                  line.startsWith("@@") ? "text-primary" : "text-content-2"
                } style={
                  line.startsWith("-") ? { color: "var(--color-danger)" } : undefined
                }>{line || " "}</div>
              ))}
            </pre>
          ) : (
            <p className="flex items-center justify-center h-full text-muted text-sm">{t("diff.selectFile")}</p>
          )}
        </div>
      </div>
    </div>
  );
}
