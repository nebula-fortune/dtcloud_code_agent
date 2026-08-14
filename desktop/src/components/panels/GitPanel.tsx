import { useState, useRef } from "react";
import { useTranslation } from "react-i18next";
import { tauriGitInfo, tauriGitCommit } from "../../lib/tauri";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { formatError } from "../../lib/utils";
import { useToast } from "../common/useToast";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import type { GitInfo } from "../../types";

export function GitPanel() {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [gitInfo, setGitInfo] = useState<GitInfo | null>(null);
  const [commitMsg, setCommitMsg] = useState("");
  const [committing, setCommitting] = useState(false);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const loadSeq = useRef(0);

  const loadGit = async () => {
    const seq = ++loadSeq.current;
    setLoading(true);
    setLoadError(null);
    try {
      const info = await tauriGitInfo();
      if (seq === loadSeq.current) {
        setGitInfo(info);
        setLoadError(null);
      }
    } catch (e) {
      if (seq === loadSeq.current) {
        const message = formatError(e, t("error.loadFailed"));
        setLoadError(message);
        toast(message, "error");
      }
    } finally {
      if (seq === loadSeq.current) setLoading(false);
    }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(loadGit);

  const handleCommit = async () => {
    if (!commitMsg.trim() || committing) return;
    const submittedDraft = commitMsg;
    setCommitting(true);
    try {
      await tauriGitCommit(submittedDraft.trim());
      setCommitMsg((current) => current === submittedDraft ? "" : current);
      toast(t("git.committed"), "success");
      void loadGit();
    } catch (e) {
      toast(formatError(e, t("error.operationFailed")), "error");
    } finally {
      setCommitting(false);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="git" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("git.title")}</span>
        <button
          onClick={loadGit}
          disabled={loading}
          aria-label={t("git.refresh")}
          title={t("git.refresh")}
          className="ml-auto text-muted hover:text-content disabled:cursor-wait disabled:opacity-50"
        >
          <Icon name="refresh" size={14} className={loading ? "animate-spin" : ""} />
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-3">
        {loading && !gitInfo && (
          <p className="text-xs text-muted text-center mt-4" role="status">{t("git.loading")}</p>
        )}
        {loadError && !loading && (
          <div className="mt-4 flex flex-col items-center gap-2 text-center">
            <p className="text-xs text-danger" role="alert">{loadError}</p>
            <button
              type="button"
              onClick={loadGit}
              className="inline-flex items-center gap-1 rounded px-2 py-1 text-xs text-muted hover:bg-surface-2 hover:text-content"
            >
              <Icon name="refresh" size={13} />
              {t("git.retry")}
            </button>
          </div>
        )}
        {gitInfo?.branch && (
          <div className="mb-3">
            <span className="text-xs text-muted">{t("git.branch")}: </span>
            <span className="text-xs text-content font-mono">{gitInfo.branch}</span>
          </div>
        )}

        {gitInfo?.commits && gitInfo.commits.length > 0 && (
          <div className="space-y-2">
            <span className="text-xs font-semibold uppercase tracking-wide text-muted">{t("git.commitHistory")}</span>
            {gitInfo.commits.slice(0, 20).map((commit) => (
              <div key={commit.hash} className="text-xs bg-surface-2 rounded p-2">
                <div className="flex items-center gap-2">
                  <span className="font-mono text-primary">{commit.hash.slice(0, 7)}</span>
                  <span className="text-muted">{commit.author}</span>
                </div>
                <p className="text-content-2 mt-1">{commit.message}</p>
              </div>
            ))}
          </div>
        )}

        {!loading && !loadError && (!gitInfo?.commits || gitInfo.commits.length === 0) && (
          <p className="text-xs text-muted text-center mt-4">{t("git.noCommits")}</p>
        )}
      </div>

      {/* Commit input */}
      <div className="p-3 border-t border-border shrink-0">
        <textarea
          value={commitMsg}
          onChange={(e) => setCommitMsg(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && !e.nativeEvent.isComposing) {
              e.preventDefault();
              void handleCommit();
            }
          }}
          aria-keyshortcuts="Control+Enter Meta+Enter"
          placeholder={t("git.commitPlaceholder")}
          rows={2}
          className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none focus:border-primary resize-none"
        />
        <button
          onClick={handleCommit}
          disabled={!commitMsg.trim() || committing}
          className="mt-2 w-full px-3 py-1.5 text-white rounded text-sm font-medium disabled:opacity-50 disabled:cursor-not-allowed"
          style={{ background: "var(--color-primary)" }}
        >
          {committing ? t("git.committing") : t("git.commit")}
        </button>
      </div>
    </div>
  );
}
