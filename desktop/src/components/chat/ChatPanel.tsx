import { useCallback, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { slashCommandsFor } from "@dtcloud/shared-ui/lib/slashCommands";
import {
  ChatPanel as SharedChatPanel,
  type ChangeView,
} from "@dtcloud/shared-ui/components/chat/ChatPanel";
import { InputArea } from "@dtcloud/shared-ui/components/chat/InputArea";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { useChat } from "../../hooks/useChat";
import { SessionMenu } from "./SessionMenu";
import { tauriGetProjectPath, tauriSearchFiles } from "../../lib/tauri";
import { useNextStepSuggestion } from "@dtcloud/shared-ui/hooks/useNextStepSuggestion";
import type { AppMode } from "../../types";

interface ChatPanelProps {
  onSendReady?: (send: (msg: string) => void) => void;
  onOpenChangeView?: (view: ChangeView, files: string[]) => void;
  mode?: AppMode;
  onModeChange?: (mode: AppMode) => void;
  onClose?: () => void;
}

export type { ChangeView };

const COMMANDS = slashCommandsFor("desktop");

/**
 * desktop 聊天面板薄壳：骨架在 @dtcloud/shared-ui 的 ChatPanel，
 * 这里保留端特有区块——plan-artifact 交接卡片、变更视图入口、
 * Tauri 文件索引数据源与 onSendReady 回调形式的 send 暴露。
 */
export function ChatPanel({ onSendReady, onOpenChangeView, mode = "build", onModeChange, onClose }: ChatPanelProps) {
  const chat = useChat(mode, onModeChange);
  const { send, planArtifact, applyPlan } = chat;
  const { t } = useTranslation();
  // 下一步建议（[chat] 规则引擎 TS 镜像）：turn 落定后占位推荐，Tab 填入。
  const { suggestion, consumeSuggestion } = useNextStepSuggestion(chat);

  // 向父组件暴露 send（BrowserPanel → ChatPanel 消息传递走这个回调）
  useEffect(() => {
    onSendReady?.(send);
  }, [send, onSendReady]);

  // `@`/`#` 文件引用的数据源：desktop 走 Tauri 文件索引，路径裁剪为项目相对路径。
  const searchFiles = useCallback(async (query: string): Promise<string[]> => {
    const root = await tauriGetProjectPath();
    const nodes = await tauriSearchFiles(root, query);
    const prefix = root.replaceAll("\\", "/").replace(/\/$/, "") + "/";
    return nodes.map((node) => {
      const path = node.path.replaceAll("\\", "/");
      return path.startsWith(prefix) ? path.slice(prefix.length) : path;
    });
  }, []);

  const toolbar = (
    <div className="flex h-11 shrink-0 items-center gap-2 border-b border-border bg-surface px-3">
      <span className="h-2 w-2 rounded-full bg-success" aria-hidden="true" />
      <div className="flex-1 min-w-0">
        <div className="text-xs font-semibold text-content">{t("chat.title")}</div>
        <div className="text-[10px] text-muted">{t("chat.ready")}</div>
      </div>
      <SessionMenu
        sessionId={chat.sessionId}
        onSwitch={chat.switchSession}
        onNew={chat.newSession}
        disabled={chat.streaming}
      />
      {onClose && (
        <Tooltip content={t("chat.close")}>
          <button
            type="button"
            onClick={onClose}
            className="grid h-7 w-7 place-items-center rounded-md text-muted hover:bg-surface-3 hover:text-content"
            aria-label={t("chat.close")}
          >
            <Icon name="close" size={14} />
          </button>
        </Tooltip>
      )}
    </div>
  );

  const planHandoff = planArtifact ? (
    <section className="border-b border-border px-3 py-2 text-xs" aria-label={t("chat.plan.handoffAria")}>
      <div className="flex items-start gap-2">
        <Icon name="tasks" size={14} className="mt-0.5 shrink-0 text-primary" />
        <div className="min-w-0 flex-1">
          <div className="font-medium text-content">{t("chat.plan.handoffTitle")}</div>
          <div className="mt-0.5 text-muted">
            {planArtifact.status === "stale"
              ? t("chat.plan.stale")
              : planArtifact.status === "applying"
                ? t("chat.plan.applying")
                : planArtifact.status === "applied"
                  ? t("chat.plan.applied")
                  : t("chat.plan.ready")}
          </div>
        </div>
        <button
          type="button"
          onClick={() => void applyPlan()}
          disabled={chat.streaming || planArtifact.status !== "ready"}
          className="inline-flex shrink-0 items-center gap-1 rounded border border-primary px-2 py-1 text-primary hover:bg-primary/10 disabled:cursor-not-allowed disabled:opacity-50"
        >
          <Icon name="play" size={12} />
          {t("chat.plan.apply")}
        </button>
      </div>
      <details className="mt-2 pl-[22px]">
        <summary className="cursor-pointer select-none text-muted hover:text-content">{t("chat.plan.review")}</summary>
        <div className="mt-2 max-h-48 overflow-y-auto whitespace-pre-wrap break-words border-l border-border pl-2 text-content-2">
          {planArtifact.content}
        </div>
      </details>
    </section>
  ) : null;

  const emptyState = (
    <div className="flex h-full items-center justify-center px-6 py-8 text-sm text-muted">
      <div className="w-full max-w-sm">
        <div className="mb-5 flex items-center gap-3">
          <span className="grid h-10 w-10 place-items-center rounded-md bg-primary text-sm font-bold text-white">D</span>
          <div>
            <div className="font-semibold text-content">{t("chat.empty")}</div>
            <div className="mt-0.5 text-xs">{t("chat.emptyHint")}</div>
          </div>
        </div>
        <div className="border-y border-border py-3 text-xs leading-5 text-muted">
          {t("chat.contextHint")}
        </div>
      </div>
    </div>
  );

  return (
    <SharedChatPanel
      chat={{
        messages: chat.messages,
        turnStatus: chat.turnStatus,
        streaming: chat.streaming,
        streamingContent: chat.currentAssistant,
        toolAnnotations: chat.toolAnnotations,
        turnSummary: chat.turnSummary,
        activeTool: chat.activeTool,
        reasoning: chat.reasoning,
        elapsed: chat.elapsed,
        formatElapsed: chat.formatElapsed,
        pendingQueue: chat.pendingQueue,
        removeFromQueue: chat.removeFromQueue,
        retryLastTurn: chat.retryLastTurn,
        regenerateLastTurn: chat.regenerateLastTurn,
        canRegenerate: chat.canRegenerate,
      }}
      toolbar={toolbar}
      planHandoff={planHandoff}
      emptyState={emptyState}
      onOpenChangeView={onOpenChangeView}
      queuePreviewPosition="above-input"
      scrollToBottomFab
      input={
        <InputArea
          onSend={(text) => {
            consumeSuggestion();
            send(text);
          }}
          onStop={chat.stop}
          streaming={chat.streaming}
          queuedCount={chat.pendingQueue.length}
          commands={COMMANDS}
          searchFiles={searchFiles}
          insertCommandWithArgs
          showQueueHint
          suggestion={suggestion}
          onSuggestionConsumed={consumeSuggestion}
        />
      }
    />
  );
}
