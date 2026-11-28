import { useCallback, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { slashCommandsFor } from "@dtcloud/shared-ui/lib/slashCommands";
import { ChatPanel as SharedChatPanel } from "@dtcloud/shared-ui/components/chat/ChatPanel";
import { InputArea } from "@dtcloud/shared-ui/components/chat/InputArea";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { useChat } from "../../hooks/useChat";
import { branchSession } from "../../lib/api";
import { useNextStepSuggestion } from "@dtcloud/shared-ui/hooks/useNextStepSuggestion";
import type { ChangeView } from "@dtcloud/shared-ui/components/chat/ChatPanel";

interface Props {
  sessionId: string;
  onNewSession: () => void;
  onSessionBranched?: (sessionId: string) => void;
  draftRequest?: { id: number; text: string } | null;
  connected: boolean;
  /** 聊天 turn 摘要的"查看变更/代码审查"入口（底部面板 + 侧栏 Git 面板） */
  onOpenChangeView?: (view: ChangeView, files: string[]) => void;
}

const EXAMPLE_PROMPTS = [
  { icon: "search", key: "understand" },
  { icon: "play", key: "build" },
  { icon: "tools", key: "debug" },
  { icon: "skills", key: "review" },
] as const;

const COMMANDS = slashCommandsFor("web");

// `@`/`#` 文件引用的数据源：webui 走本地 HTTP 服务的文件搜索。
async function searchFiles(query: string, signal: AbortSignal): Promise<string[]> {
  const response = await fetch(`/api/files/search?q=${encodeURIComponent(query)}`, {
    credentials: "same-origin",
    signal,
  });
  if (!response.ok) throw new Error("file search failed");
  const data: { results?: string[] } = await response.json();
  return data.results ?? [];
}

/**
 * webui 聊天面板薄壳：骨架在 @dtcloud/shared-ui 的 ChatPanel，
 * 这里只保留端特有区块——工具栏（连接态 + 新建会话）、分支错误横幅、
 * launchpad 空态（示例 prompt 网格）、消息分支注入与输入区配置。
 */
export function ChatPanel({ sessionId, onNewSession, onSessionBranched, draftRequest, connected, onOpenChangeView }: Props) {
  const { t } = useTranslation();
  const chat = useChat(sessionId);
  const { send } = chat;
  // 下一步建议（[chat] 规则引擎 TS 镜像）：turn 落定后占位推荐，Tab 填入。
  const { suggestion, consumeSuggestion } = useNextStepSuggestion(chat);
  const [branchingSeq, setBranchingSeq] = useState<number | null>(null);
  const branchingSeqRef = useRef<number | null>(null);
  const [branchError, setBranchError] = useState<string | null>(null);

  // guard 读 ref，state 只驱动渲染：分支开始/结束不重建 handleBranch，
  // 避免回调身份变化击穿所有可见 MessageBubble 的 memo。
  const handleBranch = useCallback(async (seq: number) => {
    if (!sessionId || branchingSeqRef.current !== null) return;
    branchingSeqRef.current = seq;
    setBranchingSeq(seq);
    setBranchError(null);
    try {
      const branchedSessionId = await branchSession(sessionId, seq);
      onSessionBranched?.(branchedSessionId);
    } catch (error) {
      setBranchError(error instanceof Error ? error.message : t("chat.branchError"));
    } finally {
      branchingSeqRef.current = null;
      setBranchingSeq(null);
    }
  }, [onSessionBranched, sessionId, t]);

  const toolbar = (
    <div className="chat-toolbar flex h-11 shrink-0 items-center gap-2 border-b border-border-1 bg-surface px-4">
      <span className={`h-2 w-2 rounded-full ${connected ? "bg-success" : "bg-danger"}`} aria-hidden="true" />
      <div className="min-w-0">
        <div className="text-xs font-semibold text-content-1">{t("chat.title")}</div>
        <div className="text-xs text-content-4">{t(connected ? "chat.ready" : "chat.unavailable")}</div>
      </div>
      <span className="ml-auto inline-flex">
        <Tooltip content={t("chat.newSession")} side="bottom">
          <button
            onClick={onNewSession}
            className="flex h-8 items-center gap-1.5 rounded-md border border-border-1 px-2.5 text-xs font-medium text-content-2 transition-colors hover:bg-surface-2 hover:text-content-1"
          >
            <Icon name="chat" size={13} />
            {t("chat.new")}
          </button>
        </Tooltip>
      </span>
    </div>
  );

  const emptyState = (
    <div className="chat-launchpad flex h-full items-center justify-center px-6 py-10 text-sm text-content-3">
      <div className="w-full max-w-2xl">
        <div className="mb-8 flex items-center gap-4">
          <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-md bg-brand text-base font-bold text-white">
          D
          </div>
          <div>
            <div className="text-lg font-semibold text-content-1">{t("chat.workspace")}</div>
            <div className="mt-1 text-sm text-content-3">{t("chat.workspaceHint")}</div>
          </div>
        </div>

        <div className="prompt-grid grid grid-cols-2 border-y border-border-1">
        {EXAMPLE_PROMPTS.map((p) => {
          const label = t(`chat.examples.${p.key}.label`);
          const text = t(`chat.examples.${p.key}.text`);
          return (
          <button
            key={p.key}
            onClick={() => send(text)}
            disabled={!connected}
            className="group flex min-h-16 w-full items-center gap-3 border-b border-border-1 px-3 py-2 text-left text-content-2 transition-colors md:odd:border-r hover:bg-surface-2 hover:text-content-1 disabled:opacity-50"
          >
            <Icon name={p.icon} size={16} className="shrink-0 text-content-3 group-hover:text-brand" />
            <div className="min-w-0 flex-1">
              <div className="text-sm font-medium">{label}</div>
              <div className="prompt-description mt-0.5 line-clamp-2 text-xs leading-5 text-content-3">{text}</div>
            </div>
            <Icon name="chevronRight" size={14} className="shrink-0 opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100" />
          </button>
          );
        })}
        </div>
      </div>
    </div>
  );

  return (
    <SharedChatPanel
      chat={chat}
      toolbar={toolbar}
      banner={branchError ? (
        <div className="branch-error" role="alert">
          <span className="min-w-0 flex-1 truncate">{branchError}</span>
          <button type="button" onClick={() => setBranchError(null)} aria-label={t("chat.closeBranchError")}>
            <Icon name="close" size={12} />
          </button>
        </div>
      ) : null}
      emptyState={emptyState}
      onOpenChangeView={onOpenChangeView}
      bubbleProps={(msg) => ({
        onBranch: msg.seq !== undefined && msg.branchable !== false ? handleBranch : undefined,
        branching: branchingSeq === msg.seq,
      })}
      scrollToBottomFab
      queuePreviewPosition="below-input"
      input={
        <InputArea
          onSend={(text) => {
            consumeSuggestion();
            send(text);
          }}
          onStop={chat.stop}
          streaming={chat.streaming}
          draftRequest={draftRequest}
          connected={connected}
          queuedCount={chat.pendingQueue.length}
          commands={COMMANDS}
          searchFiles={searchFiles}
          suggestion={suggestion}
          onSuggestionConsumed={consumeSuggestion}
        />
      }
    />
  );
}
