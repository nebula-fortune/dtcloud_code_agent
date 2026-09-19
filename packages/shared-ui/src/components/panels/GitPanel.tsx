import { useState } from "react";
import { useTranslation } from "react-i18next";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { useLatestRequest } from "../../hooks/useLatestRequest";
import { gitStatusMeta, GIT_STATUS_KIND_LABEL_KEYS } from "../../lib/gitStatus";
import { errorMessage } from "../../lib/errorMessage";
import { DiffText } from "./DiffText";
import { PanelHeader } from "./PanelPrimitives";
import { ConfirmDialog } from "../ConfirmDialog";
import { useConfirm } from "../../hooks/useConfirm";
import { useToast } from "../Toast";
import { Icon } from "../Icons";
import type { GitDiscardResult, GitFile, GitInfo, GitStatus } from "../../types/git";

/**
 * Git 面板的端适配层：desktop 注入 Tauri 命令，webui 注入 HTTP 端点。
 * 不提供 push/pull（webui）时对应头部按钮不渲染。
 */
export interface GitTransport {
  info(): Promise<GitInfo>;
  status(): Promise<GitStatus>;
  diff(path: string): Promise<string>;
  stage(paths: string[]): Promise<void>;
  unstage(paths: string[]): Promise<void>;
  discard(paths: string[]): Promise<GitDiscardResult>;
  commit(message: string): Promise<void>;
  /** 可选：提供后渲染推送按钮（desktop 专属） */
  push?(): Promise<string>;
  /** 可选：提供后渲染拉取按钮（desktop 专属；成功后自动刷新列表） */
  pull?(): Promise<string>;
}

interface GitPanelProps {
  transport: GitTransport;
}

export function GitPanel({ transport }: GitPanelProps) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [gitInfo, setGitInfo] = useState<GitInfo | null>(null);
  const [files, setFiles] = useState<GitFile[]>([]);
  const [commitMsg, setCommitMsg] = useState("");
  const [committing, setCommitting] = useState(false);
  const [pushing, setPushing] = useState(false);
  const [pulling, setPulling] = useState(false);
  // stage/unstage/stageAll 共用一个 busy：防止连点重复打后端
  const [fileOpBusy, setFileOpBusy] = useState(false);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  // 展开的 diff：path 为 null 表示全部收起
  const [diffPath, setDiffPath] = useState<string | null>(null);
  const [diffText, setDiffText] = useState("");
  const [diffLoading, setDiffLoading] = useState(false);
  const loadReq = useLatestRequest();
  const diffReq = useLatestRequest();
  const { confirm, state: confirmState, handleResult } = useConfirm();

  const loadGit = async () => {
    const seq = loadReq.begin();
    setLoading(true);
    setLoadError(null);
    try {
      const [info, status] = await Promise.all([transport.info(), transport.status()]);
      if (!loadReq.isCurrent(seq)) return;
      setGitInfo(info);
      setFiles(status.files);
      setLoadError(null);
    } catch (e) {
      if (!loadReq.isCurrent(seq)) return;
      const message = errorMessage(e, t("error.loadFailed"));
      setLoadError(message);
      toast(message, "error");
    } finally {
      if (loadReq.isCurrent(seq)) setLoading(false);
    }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载
  usePanelRefresh(loadGit);

  const handleStage = async (path: string) => {
    if (fileOpBusy) return;
    setFileOpBusy(true);
    try {
      await transport.stage([path]);
      await loadGit();
    } catch (e) {
      toast(errorMessage(e, t("git.stageFailed")), "error");
    } finally {
      setFileOpBusy(false);
    }
  };

  const handleUnstage = async (path: string) => {
    if (fileOpBusy) return;
    setFileOpBusy(true);
    try {
      await transport.unstage([path]);
      await loadGit();
    } catch (e) {
      toast(errorMessage(e, t("git.unstageFailed")), "error");
    } finally {
      setFileOpBusy(false);
    }
  };

  // untracked 文件在 index 里没有 diff，不提供展开
  const handleToggleDiff = async (file: GitFile) => {
    if (file.untracked) return;
    if (diffPath === file.path) {
      setDiffPath(null);
      setDiffText("");
      return;
    }
    const seq = diffReq.begin();
    setDiffPath(file.path);
    setDiffText("");
    setDiffLoading(true);
    try {
      const text = await transport.diff(file.path);
      if (diffReq.isCurrent(seq)) setDiffText(text);
    } catch (e) {
      if (diffReq.isCurrent(seq)) setDiffText(errorMessage(e, t("git.diffFailed")));
    } finally {
      if (diffReq.isCurrent(seq)) setDiffLoading(false);
    }
  };

  const handleStageAll = async () => {
    if (fileOpBusy || files.length === 0) return;
    setFileOpBusy(true);
    try {
      await transport.stage(files.map((f) => f.path));
      await loadGit();
    } catch (e) {
      toast(errorMessage(e, t("git.stageFailed")), "error");
    } finally {
      setFileOpBusy(false);
    }
  };

  const handleDiscard = async (file: GitFile) => {
    const ok = await confirm({
      message: t("git.discardConfirm", { name: file.path }),
      confirmText: t("common.delete"),
      danger: true,
    });
    if (!ok) return;
    try {
      await transport.discard([file.path]);
      toast(t("git.discarded", { name: file.path }), "success");
      await loadGit();
    } catch (e) {
      toast(errorMessage(e, t("error.operationFailed")), "error");
    }
  };

  const handleCommit = async () => {
    if (!commitMsg.trim() || committing) return;
    const submittedDraft = commitMsg;
    setCommitting(true);
    try {
      await transport.commit(submittedDraft.trim());
      setCommitMsg((current) => (current === submittedDraft ? "" : current));
      toast(t("git.committed"), "success");
      void loadGit();
    } catch (e) {
      toast(errorMessage(e, t("error.operationFailed")), "error");
    } finally {
      setCommitting(false);
    }
  };

  const handlePush = async () => {
    if (pushing || !transport.push) return;
    setPushing(true);
    try {
      await transport.push();
      toast(t("git.pushed"), "success");
    } catch (e) {
      toast(errorMessage(e, t("git.pushFailed")), "error");
    } finally {
      setPushing(false);
    }
  };

  const handlePull = async () => {
    if (pulling || !transport.pull) return;
    setPulling(true);
    try {
      await transport.pull();
      toast(t("git.pulled"), "success");
      // pull 改变工作区与历史，成功后立即刷新列表（push 不改本地，无需）
      await loadGit();
    } catch (e) {
      toast(errorMessage(e, t("git.pullFailed")), "error");
    } finally {
      setPulling(false);
    }
  };

  const stagedCount = files.filter((f) => f.staged && !f.has_unstaged).length;

  return (
    <div className="flex flex-col h-full">
      <PanelHeader
        icon="git"
        title={t("git.title")}
        action={
          <div className="flex items-center gap-1">
            {transport.pull && (
              <button
                onClick={handlePull}
                disabled={pulling}
                aria-label={t("git.pull")}
                title={t("git.pull")}
                className="grid h-7 w-7 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content disabled:opacity-50"
              >
                <Icon name="loading" size={14} className={pulling ? "animate-spin" : "hidden"} />
                {!pulling && <span aria-hidden="true" className="text-xs font-medium">↓</span>}
              </button>
            )}
            {transport.push && (
              <button
                onClick={handlePush}
                disabled={pushing}
                aria-label={t("git.push")}
                title={t("git.push")}
                className="grid h-7 w-7 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content disabled:opacity-50"
              >
                <Icon name="loading" size={14} className={pushing ? "animate-spin" : "hidden"} />
                {!pushing && <span aria-hidden="true" className="text-xs font-medium">↑</span>}
              </button>
            )}
            <button
              onClick={loadGit}
              disabled={loading}
              aria-label={t("git.refresh")}
              title={t("git.refresh")}
              className="grid h-7 w-7 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content disabled:opacity-50"
            >
              <Icon name="refresh" size={14} className={loading ? "animate-spin" : ""} />
            </button>
          </div>
        }
      />

      <div className="flex-1 overflow-y-auto p-3">
        {loading && !gitInfo && (
          <p className="mt-4 text-center text-xs text-muted" role="status">{t("git.loading")}</p>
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
              {t("common.retry")}
            </button>
          </div>
        )}
        {gitInfo?.branch && (
          <div className="mb-3">
            <span className="text-xs text-muted">{t("git.branch")}: </span>
            <span className="font-mono text-xs text-content">{gitInfo.branch}</span>
          </div>
        )}

        {/* 工作区变更：commit 只提交已暂存内容，这里补齐 stage/discard 交互 */}
        {files.length > 0 && (
          <div className="mb-3 space-y-1">
            <div className="flex items-center justify-between">
              <span className="text-xs font-semibold uppercase tracking-wide text-muted">
                {t("git.changes", { count: files.length })}
              </span>
              {files.some((f) => !(f.staged && !f.has_unstaged)) && (
                <button
                  onClick={handleStageAll}
                  disabled={fileOpBusy}
                  className="rounded px-1.5 py-0.5 text-xs text-muted hover:text-content disabled:opacity-50"
                >
                  {t("git.stageAll")}
                </button>
              )}
            </div>
            <ul>
              {files.map((file) => {
                const meta = gitStatusMeta(file.status);
                const labelKey = GIT_STATUS_KIND_LABEL_KEYS[meta.kind];
                const fullyStaged = file.staged && !file.has_unstaged;
                const isDiffOpen = diffPath === file.path;
                return (
                  <li key={file.path} className="group rounded">
                    <div className="flex items-center gap-2 px-1.5 py-1.5">
                      <button
                        type="button"
                        onClick={() => handleToggleDiff(file)}
                        disabled={file.untracked}
                        aria-expanded={isDiffOpen}
                        title={file.untracked ? t("git.statusUntracked") : t("git.showDiff")}
                        aria-label={`${t("git.showDiff")} ${file.path}`}
                        className="flex min-w-0 flex-1 items-center gap-2 text-left disabled:cursor-default"
                      >
                        <span
                          className="w-4 shrink-0 text-center font-mono text-xs font-semibold"
                          style={{ color: meta.color }}
                          title={t(labelKey)}
                          aria-label={t(labelKey)}
                        >
                          {meta.label}
                        </span>
                        <span className="min-w-0 flex-1 truncate font-mono text-xs text-content-2" title={file.path}>
                          {file.path}
                        </span>
                      </button>
                      {fullyStaged ? (
                        <button
                          onClick={() => handleUnstage(file.path)}
                          disabled={fileOpBusy}
                          title={t("git.unstage")}
                          aria-label={`${t("git.unstage")} ${file.path}`}
                          className="grid h-7 w-7 shrink-0 place-items-center rounded text-sm text-muted transition-colors hover:bg-surface-3 hover:text-primary disabled:opacity-50"
                        >
                          −
                        </button>
                      ) : (
                        <button
                          onClick={() => handleStage(file.path)}
                          disabled={fileOpBusy}
                          title={t("git.stage")}
                          aria-label={`${t("git.stage")} ${file.path}`}
                          className="grid h-7 w-7 shrink-0 place-items-center rounded text-sm text-muted transition-colors hover:bg-surface-3 hover:text-primary disabled:opacity-50"
                        >
                          +
                        </button>
                      )}
                      <button
                        onClick={() => handleDiscard(file)}
                        aria-label={`${t("git.discard")} ${file.path}`}
                        title={t("git.discard")}
                        className="grid h-7 w-7 shrink-0 place-items-center rounded text-muted hover:bg-surface-3 hover:text-danger"
                      >
                        <Icon name="close" size={12} />
                      </button>
                    </div>
                    {isDiffOpen && (
                      <div className="border-t border-border/60 px-2 py-1.5">
                        {diffLoading ? (
                          <p className="text-xs text-muted">{t("common.loading")}</p>
                        ) : diffText ? (
                          <DiffText text={diffText} wrap className="max-h-64 rounded bg-base p-2 text-[11px]" />
                        ) : (
                          <p className="text-xs text-muted">{t("git.diffEmpty")}</p>
                        )}
                      </div>
                    )}
                  </li>
                );
              })}
            </ul>
          </div>
        )}
        {!loading && !loadError && files.length === 0 && (
          <p className="mt-2 text-center text-xs text-muted">
            {gitInfo?.commits && gitInfo.commits.length > 0 ? t("git.noChanges") : t("git.noCommits")}
          </p>
        )}

        {gitInfo?.commits && gitInfo.commits.length > 0 && (
          <div className="space-y-2">
            <span className="text-xs font-semibold uppercase tracking-wide text-muted">{t("git.commitHistory")}</span>
            {gitInfo.commits.map((commit) => (
              <div key={commit.hash} className="rounded bg-surface-2 p-2 text-xs">
                <div className="flex items-center gap-2">
                  <span className="font-mono text-primary">{commit.hash.slice(0, 7)}</span>
                  <span className="text-muted">{commit.author}</span>
                </div>
                <p className="mt-1 text-content-2">{commit.message}</p>
              </div>
            ))}
          </div>
        )}
      </div>

      {/* Commit input：只提交已暂存内容（stagedCount 提示） */}
      <div className="shrink-0 border-t border-border p-3">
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
          aria-label={t("git.commitPlaceholder")}
          rows={2}
          className="w-full resize-none rounded border border-border bg-base px-2 py-1.5 text-sm text-content outline-none focus:border-primary"
        />
        <div className="mt-2 flex items-center gap-2">
          {stagedCount > 0 && (
            <span className="text-xs text-muted">{t("git.stagedCount", { count: stagedCount })}</span>
          )}
          <button
            onClick={handleCommit}
            disabled={!commitMsg.trim() || committing}
            title={t("git.commitHint")}
            className="ml-auto w-28 rounded px-3 py-1.5 text-sm font-medium text-white disabled:cursor-not-allowed disabled:opacity-50"
            style={{ background: "var(--color-primary)" }}
          >
            {committing ? t("git.committing") : t("git.commit")}
          </button>
        </div>
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
