import { useState, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { usePanelRefresh } from "../../hooks/usePanelRefresh";
import { useLatestRequest } from "../../hooks/useLatestRequest";
import { gitStatusMeta } from "../../lib/gitStatus";
import { errorMessage } from "../../lib/errorMessage";
import { DiffText } from "./DiffText";
import { ConfirmDialog } from "../ConfirmDialog";
import { useConfirm } from "../../hooks/useConfirm";
import { useToast } from "../Toast";
import { Icon } from "../Icons";
import type { GitDiscardResult, GitFile, GitStatus } from "../../types/git";

/** Diff 面板需要的 Git 操作子集（从 GitTransport 裁剪）。 */
export interface DiffTransport {
  status(): Promise<GitStatus>;
  diff(path: string): Promise<string>;
  stage(paths: string[]): Promise<void>;
  discard(paths: string[]): Promise<GitDiscardResult>;
}

interface DiffPanelProps {
  transport: DiffTransport;
  /** 聊天"查看变更"入口传入的本轮文件；空 = 全工作区视角 */
  preferredPaths?: readonly string[];
  /** 本轮变更范围操作（接受本轮/撤销本轮）；desktop 传入，webui 不渲染 */
  enableTurnActions?: boolean;
}

// 空默认值必须是模块级常量：字面量 [] 每次渲染都是新引用，
// 会作为 usePanelRefresh 的 extraDeps 触发无限重载循环（审查 B6）。
const EMPTY_PREFERRED_PATHS: readonly string[] = [];

export function DiffPanel({
  transport,
  preferredPaths = EMPTY_PREFERRED_PATHS,
  enableTurnActions = false,
}: DiffPanelProps) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [changes, setChanges] = useState<GitFile[]>([]);
  const [selectedFile, setSelectedFile] = useState<string | null>(null);
  const [diff, setDiff] = useState("");
  const [diffLoading, setDiffLoading] = useState(false);
  const [diffError, setDiffError] = useState<string | null>(null);
  // B5：stage/discard 后当前文件的 diff 语义已变（工作区→暂存区），但
  // selectedFile 不变导致 diff effect 不重跑——版本号递增强制重拉。
  const [diffVersion, setDiffVersion] = useState(0);
  const [operating, setOperating] = useState(false);
  // load 与单文件 diff 各自独立防竞态：快速切换文件/刷新时旧慢响应不得覆盖新状态
  const loadReq = useLatestRequest();
  const diffReq = useLatestRequest();
  const { confirm, state: confirmState, handleResult } = useConfirm();
  // t 引用不稳定（部分 i18n 配置/mock 下每次渲染都是新函数），
  // 异步 catch 里经 ref 取最新 t，避免把 t 放进 effect 依赖引发重取循环
  const tRef = useRef(t);
  useEffect(() => { tRef.current = t; });

  const load = async () => {
    const seq = loadReq.begin();
    try {
      const status = await transport.status();
      if (!loadReq.isCurrent(seq)) return;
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
      if (loadReq.isCurrent(seq)) toast(errorMessage(e, t("error.loadFailed")), "error");
    }
  };

  // 统一刷新：挂载（面板激活）+ 窗口重新聚焦/恢复可见时重载；
  // preferredPaths 变化（切换变更集）时也重载。
  // load 经 usePanelRefresh 内部 ref 取最新闭包，t/toast 始终是最新值
  usePanelRefresh(load, [preferredPaths]);

  useEffect(() => {
    if (!selectedFile) return;
    const seq = diffReq.begin();
    setDiffLoading(true);
    setDiffError(null);
    transport.diff(selectedFile)
      .then((text) => {
        if (diffReq.isCurrent(seq)) setDiff(text);
      })
      .catch((e: unknown) => {
        // diff 拉取失败必须可见，不能静默当空 diff 处理
        if (diffReq.isCurrent(seq)) setDiffError(errorMessage(e, tRef.current("git.diffFailed")));
      })
      .finally(() => {
        if (diffReq.isCurrent(seq)) setDiffLoading(false);
      });
  }, [selectedFile, diffVersion, diffReq, transport]);

  const scopeChanges = preferredPaths.length > 0
    ? changes.filter((file) => preferredPaths.includes(file.path))
    : [];

  const accept = async (paths: string[]) => {
    if (operating || paths.length === 0) return;
    setOperating(true);
    try {
      await transport.stage(paths);
      toast(t("diff.accepted", { count: paths.length }), "success");
      setDiffVersion((v) => v + 1);
      await load();
    } catch (e) {
      toast(errorMessage(e, t("error.operationFailed")), "error");
    } finally {
      setOperating(false);
    }
  };

  const discard = async (paths: string[]) => {
    if (operating || paths.length === 0) return;
    const ok = await confirm({
      message: t(paths.length > 1 ? "diff.confirmTurnTitle" : "diff.confirmFileTitle"),
      description: t("diff.confirmDescription", {
        count: paths.length,
        untracked: changes.filter((file) => paths.includes(file.path) && file.untracked).length,
      }),
      items: paths,
      confirmText: t("diff.confirmDiscard"),
      danger: true,
    });
    if (!ok) return;
    setOperating(true);
    try {
      const result = await transport.discard(paths);
      toast(t("diff.discarded", {
        restored: result.restored.length,
        deleted: result.deleted_untracked.length,
      }), "success");
      setDiffVersion((v) => v + 1);
      await load();
    } catch (e) {
      toast(errorMessage(e, t("error.operationFailed")), "error");
    } finally {
      setOperating(false);
    }
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="diff" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("diff.title")}</span>
        {enableTurnActions && scopeChanges.length > 0 && (
          <div className="ml-auto flex items-center gap-1.5">
            <button
              type="button"
              disabled={operating}
              onClick={() => accept(scopeChanges.map((file) => file.path))}
              className="inline-flex items-center gap-1 rounded border border-border px-2 py-1 text-xs text-content hover:border-primary hover:text-primary disabled:opacity-50"
            >
              <Icon name="check" size={12} />
              {t("diff.acceptTurn")}
            </button>
            <button
              type="button"
              disabled={operating}
              onClick={() => discard(scopeChanges.map((file) => file.path))}
              className="inline-flex items-center gap-1 rounded border border-danger/50 px-2 py-1 text-xs text-danger hover:bg-danger/10 disabled:opacity-50"
            >
              <Icon name="trash" size={12} />
              {t("diff.undoTurn")}
            </button>
          </div>
        )}
        <button onClick={load} aria-label={t("git.refresh")} title={t("git.refresh")} className={`${enableTurnActions && scopeChanges.length > 0 ? "ml-2" : "ml-auto"} text-muted hover:text-content`}>
          <Icon name="refresh" size={14} />
        </button>
      </div>

      <div className="flex flex-1 min-h-0">
        {/* File list */}
        <div className="w-56 border-r border-border overflow-y-auto max-md:w-36">
          {changes.map((file) => {
            const accepted = file.staged && !file.has_unstaged && !file.untracked;
            return (
            <div key={file.path} className={`flex items-center text-sm ${selectedFile === file.path ? "bg-surface-3 border-l-2 border-primary" : "hover:bg-surface-2"}`}>
              <button
                type="button"
                aria-pressed={selectedFile === file.path}
                onClick={() => setSelectedFile(file.path)}
                className="flex min-w-0 flex-1 items-center gap-2 px-3 py-1.5 text-left outline-none focus-visible:bg-surface-3"
              >
                <span className="font-mono text-xs w-4 shrink-0" style={{ color: gitStatusMeta(file.status).color }}>{gitStatusMeta(file.status).label}</span>
                <span className="truncate text-content-2" title={file.path}>{file.path}</span>
              </button>
              <button
                type="button"
                disabled={operating || accepted}
                onClick={() => accept([file.path])}
                aria-label={t(accepted ? "diff.acceptedFile" : "diff.acceptFile", { path: file.path })}
                title={t(accepted ? "diff.acceptedFile" : "diff.acceptFile", { path: file.path })}
                className={`mr-0.5 p-1 disabled:opacity-50 ${accepted ? "text-success" : "text-muted hover:text-success"}`}
              >
                <Icon name="check" size={12} />
              </button>
              <button
                type="button"
                disabled={operating}
                onClick={() => discard([file.path])}
                aria-label={t("diff.discardFile", { path: file.path })}
                title={t("diff.discardFile", { path: file.path })}
                className="mr-1 p-1 text-muted hover:text-danger disabled:opacity-50"
              >
                <Icon name="trash" size={12} />
              </button>
            </div>
            );
          })}
          {changes.length === 0 && (
            <p className="px-3 py-4 text-xs text-muted text-center">{t("diff.noChanges")}</p>
          )}
        </div>

        {/* Diff content */}
        <div className="flex-1 overflow-auto bg-base">
          {diffLoading ? (
            <p className="flex items-center justify-center h-full text-muted text-sm" role="status">{t("common.loading")}</p>
          ) : diffError ? (
            <p className="flex items-center justify-center h-full text-sm text-danger" role="alert">{diffError}</p>
          ) : (
            <DiffText
              text={diff}
              className="p-2 text-xs"
              empty={<p className="flex items-center justify-center h-full text-muted text-sm">{t("diff.selectFile")}</p>}
            />
          )}
        </div>
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
