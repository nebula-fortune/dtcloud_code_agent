import { Suspense, lazy } from "react";
import { useTranslation } from "react-i18next";
import { ConnectionBanner } from "./ConnectionBanner";
import type { ChangeView } from "@dtcloud/shared-ui/components/chat/ChatPanel";

const ChatPanel = lazy(() =>
  import("../chat/ChatPanel").then((m) => ({ default: m.ChatPanel }))
);

interface Props {
  sessionId: string | null;
  connectionState: "connecting" | "connected" | "offline";
  sessionError: string | null;
  onRetry: () => void;
  draftRequest: { id: number; text: string } | null;
  onNewSession: () => Promise<boolean>;
  onSessionBranched: (id: string) => void;
  onOpenChangeView: (view: ChangeView, files: string[]) => void;
}

/** 主区：连接横幅（非 connected 时）+ 聊天面板。ShellLayout 的 main 插槽外层是
 *  横向 flex，横幅需纵向叠在聊天区上方，故这里包一层 column。 */
export function MainSection({
  sessionId,
  connectionState,
  sessionError,
  onRetry,
  draftRequest,
  onNewSession,
  onSessionBranched,
  onOpenChangeView,
}: Props) {
  const { t } = useTranslation();
  return (
    <div className="flex-1 min-w-0 min-h-0 flex flex-col">
      <ConnectionBanner connectionState={connectionState} error={sessionError} onRetry={onRetry} />
      <div className="flex-1 min-h-0 flex">
        <Suspense fallback={
          <div className="flex-1 flex items-center justify-center text-content-3 text-sm">{t("app.loadingChat")}</div>
        }>
          <ChatPanel
            key={sessionId ?? "loading"}
            sessionId={sessionId ?? ""}
            onNewSession={onNewSession}
            onSessionBranched={onSessionBranched}
            draftRequest={draftRequest}
            connected={connectionState === "connected" && !!sessionId}
            onOpenChangeView={onOpenChangeView}
          />
        </Suspense>
      </div>
    </div>
  );
}
