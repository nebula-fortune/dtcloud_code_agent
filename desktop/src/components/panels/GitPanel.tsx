import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { tauriGitInfo, tauriGitCommit } from "../../lib/tauri";
import { Icon } from "../common/Icons";
import type { GitInfo } from "../../types";

export function GitPanel() {
  const { t } = useTranslation();
  const [gitInfo, setGitInfo] = useState<GitInfo | null>(null);
  const [commitMsg, setCommitMsg] = useState("");

  const loadGit = async () => {
    try {
      const info = await tauriGitInfo();
      setGitInfo(info);
    } catch {}
  };

  useEffect(() => {
    loadGit();
  }, []);

  const handleCommit = async () => {
    if (!commitMsg.trim()) return;
    try {
      await tauriGitCommit(commitMsg);
      setCommitMsg("");
      loadGit();
    } catch {}
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="git" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">Git</span>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {gitInfo?.branch && (
          <div className="mb-3">
            <span className="text-xs text-muted">{t("git.branch")}: </span>
            <span className="text-xs text-content font-mono">{gitInfo.branch}</span>
          </div>
        )}

        {gitInfo?.commits && gitInfo.commits.length > 0 && (
          <div className="space-y-2">
            <span className="text-xs font-semibold uppercase tracking-wide text-muted">{t("git.commitHistory")}</span>
            {gitInfo.commits.slice(0, 20).map((commit, i) => (
              <div key={i} className="text-xs bg-surface-2 rounded p-2">
                <div className="flex items-center gap-2">
                  <span className="font-mono text-primary">{commit.hash.slice(0, 7)}</span>
                  <span className="text-muted">{commit.author}</span>
                </div>
                <p className="text-content-2 mt-1">{commit.message}</p>
              </div>
            ))}
          </div>
        )}

        {(!gitInfo?.commits || gitInfo.commits.length === 0) && (
          <p className="text-xs text-muted text-center mt-4">{t("git.noCommits")}</p>
        )}
      </div>

      {/* Commit input */}
      <div className="p-3 border-t border-border shrink-0">
        <textarea
          value={commitMsg}
          onChange={(e) => setCommitMsg(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && e.ctrlKey) {
              e.preventDefault();
              handleCommit();
            }
          }}
          placeholder={t("git.commitPlaceholder")}
          rows={2}
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary resize-none"
        />
        <button
          onClick={handleCommit}
          disabled={!commitMsg.trim()}
          className="mt-2 w-full px-3 py-1.5 text-white rounded text-sm font-medium disabled:opacity-50"
          style={{ background: "var(--color-primary)" }}
        >
          {t("git.commit")}
        </button>
      </div>
    </div>
  );
}
