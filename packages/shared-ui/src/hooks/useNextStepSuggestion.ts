import { useEffect, useState } from "react";
import { nextStepSuggestion } from "../lib/nextStepSuggestion";
import type { Message } from "../types/chat";
import { isTurnActive, type TurnStatus, type TurnSummary } from "../types/turn";

interface UseNextStepSuggestionInput {
  messages: Message[];
  turnStatus: TurnStatus | null;
  turnSummary: TurnSummary | null;
}

/**
 * 「下一步建议」（桌面/WebUI 承接，对标 MiniMax Code prompt suggestions）：
 * turn 落定且不在流式时，从本轮结果推导一条「可能想说的下一句」；
 * `InputArea` 把它灰显为占位文本、Tab 整句填入。
 *
 * 规则与 TUI（`tui/app/suggestion.rs`）同套；建议仅做占位，不自动发送。
 * 生命周期：新 turn 开始（status 转 active）或用户消费（打字 / Tab）即清除。
 */
export function useNextStepSuggestion({
  messages,
  turnStatus,
  turnSummary,
}: UseNextStepSuggestionInput): {
  suggestion: string | null;
  consumeSuggestion: () => void;
} {
  const [suggestion, setSuggestion] = useState<string | null>(null);

  useEffect(() => {
    if (isTurnActive(turnStatus)) {
      // 新 turn 开始：旧建议作废（提交后输入为空，不清会闪现旧建议）。
      setSuggestion(null);
      return;
    }
    if (turnStatus === null) return; // 尚未有任何 turn
    const lastPrompt = [...messages]
      .reverse()
      .find((m) => m.role === "user")?.content;
    setSuggestion(
      nextStepSuggestion({ status: turnStatus, summary: turnSummary, lastPrompt }),
    );
  }, [turnStatus, turnSummary, messages]);

  return {
    suggestion,
    consumeSuggestion: () => setSuggestion(null),
  };
}
