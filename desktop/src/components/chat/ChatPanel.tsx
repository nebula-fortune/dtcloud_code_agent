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
import { usePersistedState } from "@dtcloud/shared-ui/shell/storage";
import { useNextStepSuggestion } from "@dtcloud/shared-ui/hooks/useNextStepSuggestion";
import { useChat, type ChatSlot } from "../../hooks/useChat";
import { SessionMenu } from "./SessionMenu";
import { tauriGetProjectPath, tauriSearchFiles } from "../../lib/tauri";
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
 * 两路对话的摆放方式：
 * - `tabs`（默认）= 单栏，靠会话菜单切换（与双槽之前的行为完全一致）
 * - `columns` = 左右并排，两路各一个输入框
 * - `rows` = 上下堆叠，适合窄窗口
 *
 * 默认取 `tabs` 是刻意的：不主动开第二路时，界面与改动前逐字一致。
 */
type PaneLayout = "tabs" | "columns" | "rows";

const LAYOUT_STORAGE_KEY = "dtcloud-chat-pane-layout";

const LAYOUTS: Array<{ key: PaneLayout; labelKey: string }> = [
  { key: "tabs", labelKey: "chat.layout.tabs" },
  { key: "columns", labelKey: "chat.layout.columns" },
  { key: "rows", labelKey: "chat.layout.rows" },
];

interface ChatPaneProps {
  slot: ChatSlot;
  isPrimary: boolean;
  searchFiles: (query: string) => Promise<string[]>;
  onOpenChangeView?: (view: ChangeView, files: string[]) => void;
  /** 主槽专用：面板表头（含布局开关与会话菜单）。 */
  toolbar?: React.ReactNode;
  /** 主槽专用：plan 交接卡片。 */
  planHandoff?: React.ReactNode;
  emptyState: React.ReactNode;
}

/**
 * 一路对话。
 *
 * 为什么是组件而不是 `renderPane()` 函数：`useNextStepSuggestion` 是 hook，必须
 * 在该路的组件实例里调用。写成函数就会在 `ChatPanel` 顶层被调用两次——第二路
 * 不存在时也照样调，等于给一个空会话跑建议引擎。
 */
function ChatPane({
  slot,
  isPrimary,
  searchFiles,
  onOpenChangeView,
  toolbar,
  planHandoff,
  emptyState,
}: ChatPaneProps) {
  const { t } = useTranslation();
  const { suggestion, consumeSuggestion } = useNextStepSuggestion(slot);

  return (
    <div
      className="flex h-full min-h-0 min-w-0 flex-1 flex-col"
      data-testid={isPrimary ? "chat-pane-primary" : "chat-pane-secondary"}
    >
      {!isPrimary && (
        <div
          className="flex h-8 shrink-0 items-center gap-2 border-b border-border bg-surface-2 px-3"
          data-testid="chat-pane-secondary-header"
        >
          <span className="h-1.5 w-1.5 rounded-full bg-primary" aria-hidden="true" />
          <span className="truncate text-[11px] text-muted">
            {slot.sessionId ?? t("chat.pane.noSession")}
          </span>
        </div>
      )}
      <SharedChatPanel
        chat={{
          messages: slot.messages,
          turnStatus: slot.turnStatus,
          streaming: slot.streaming,
          streamingContent: slot.currentAssistant,
          toolAnnotations: slot.toolAnnotations,
          turnSummary: slot.turnSummary,
          activeTool: slot.activeTool,
          reasoning: slot.reasoning,
          elapsed: slot.elapsed,
          formatElapsed: slot.formatElapsed,
          pendingQueue: slot.pendingQueue,
          removeFromQueue: slot.removeFromQueue,
          retryLastTurn: slot.retryLastTurn,
          regenerateLastTurn: slot.regenerateLastTurn,
          canRegenerate: slot.canRegenerate,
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
              slot.send(text);
            }}
            onStop={slot.stop}
            streaming={slot.streaming}
            queuedCount={slot.pendingQueue.length}
            commands={COMMANDS}
            searchFiles={searchFiles}
            insertCommandWithArgs
            showQueueHint
            suggestion={suggestion}
            onSuggestionConsumed={consumeSuggestion}
          />
        }
      />
    </div>
  );
}

/**
 * desktop 聊天面板薄壳：骨架在 @dtcloud/shared-ui 的 ChatPanel，
 * 这里保留端特有区块——plan-artifact 交接卡片、变更视图入口、
 * Tauri 文件索引数据源与 onSendReady 回调形式的 send 暴露。
 *
 * 双槽（#281）之后这里还负责「两路怎么摆」：两路各自是一份独立的聊天状态，
 * 因此每个格子都要自带输入框与停止按钮。
 */
export function ChatPanel({ onSendReady, onOpenChangeView, mode = "build", onModeChange, onClose }: ChatPanelProps) {
  const chat = useChat(mode, onModeChange);
  const { t } = useTranslation();

  // 主槽就是 useChat 铺平返回的那份；副槽是上一个会话。
  const primarySlot: ChatSlot = chat;
  const secondarySlot = chat.secondary;
  const hasSecondary = Boolean(secondarySlot.sessionId);

  // 布局选择持久化：用户选定一次后，重开面板仍是他偏好的摆法。
  const [paneLayout, setPaneLayout] = usePersistedState<PaneLayout>({
    key: LAYOUT_STORAGE_KEY,
    // 只接受已知值：localStorage 里的脏数据不该让面板渲染出未知布局。
    parse: (raw) => (raw === "tabs" || raw === "columns" || raw === "rows" ? raw : null),
    defaultValue: () => "tabs",
  });

  const primarySend = primarySlot.send;
  const { planArtifact, applyPlan } = chat;

  // 向父组件暴露 send（BrowserPanel → ChatPanel 消息传递走这个回调）
  useEffect(() => {
    onSendReady?.(primarySend);
  }, [primarySend, onSendReady]);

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

  const layoutSwitch = (
    <div
      className="flex items-center gap-0.5 rounded-md border border-border p-0.5"
      role="group"
      aria-label={t("chat.layout.aria")}
      data-testid="chat-layout-switch"
    >
      {LAYOUTS.map((option) => (
        <button
          key={option.key}
          type="button"
          onClick={() => setPaneLayout(option.key)}
          // 只有一路会话时，并排/堆叠会留一个空格子——置灰而不是让人点了没反应。
          disabled={option.key !== "tabs" && !hasSecondary}
          aria-pressed={paneLayout === option.key}
          data-testid={`chat-layout-${option.key}`}
          title={t(option.labelKey)}
          className={`h-6 rounded px-1.5 text-[10px] leading-6 ${
            paneLayout === option.key ? "bg-primary text-white" : "text-muted hover:bg-surface-3 hover:text-content"
          } disabled:cursor-not-allowed disabled:opacity-40`}
        >
          {t(option.labelKey)}
        </button>
      ))}
    </div>
  );

  const toolbar = (
    <div className="flex h-11 shrink-0 items-center gap-2 border-b border-border bg-surface px-3">
      <span className="h-2 w-2 rounded-full bg-success" aria-hidden="true" />
      <div className="flex-1 min-w-0">
        <div className="text-xs font-semibold text-content">{t("chat.title")}</div>
        <div className="text-[10px] text-muted">{t("chat.ready")}</div>
      </div>
      {layoutSwitch}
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

  // 只有一路会话，或用户选了标签模式：单栏（与双槽之前完全一致）。
  if (paneLayout === "tabs" || !hasSecondary) {
    return (
      <ChatPane
        slot={primarySlot}
        isPrimary
        searchFiles={searchFiles}
        onOpenChangeView={onOpenChangeView}
        toolbar={toolbar}
        planHandoff={planHandoff}
        emptyState={emptyState}
      />
    );
  }

  const stacked = paneLayout === "rows";
  return (
    <div
      className={`flex h-full min-h-0 ${stacked ? "flex-col" : "flex-row"}`}
      data-testid={`chat-pane-layout-${paneLayout}`}
    >
      <div className={`flex min-h-0 min-w-0 flex-1 flex-col ${stacked ? "border-b" : "border-r"} border-border`}>
        <ChatPane
          slot={primarySlot}
          isPrimary
          searchFiles={searchFiles}
          onOpenChangeView={onOpenChangeView}
          toolbar={toolbar}
          planHandoff={planHandoff}
          emptyState={emptyState}
        />
      </div>
      <ChatPane
        slot={secondarySlot}
        isPrimary={false}
        searchFiles={searchFiles}
        onOpenChangeView={onOpenChangeView}
        emptyState={emptyState}
      />
    </div>
  );
}
