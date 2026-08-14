import { useMemo } from "react";
import { useChatCore } from "@dtcloud/shared-ui/hooks/useChatCore";
import { formatSlashCommandHelp } from "@dtcloud/shared-ui/lib/slashCommands";
import { createSseChatTransport } from "../lib/chatTransport";
import i18n from "../i18n";

// 工具输出可能很长；时间线只需要足够定位问题的单行摘要。
function summarizeToolFailure(result: string): string {
  const normalized = result.replace(/\s+/g, " ").trim();
  if (!normalized) return i18n.t("runtime.toolFailed");
  return normalized.length > 240 ? `${normalized.slice(0, 239)}…` : normalized;
}

/**
 * webui 聊天薄壳：公共状态机在 @dtcloud/shared-ui 的 useChatCore，
 * 这里只保留 SSE transport、i18n 文案注入和 /clear、/help 本地命令。
 */
export function useChat(sessionId: string) {
  const transport = useMemo(createSseChatTransport, []);

  return useChatCore({
    transport,
    sessionId,
    perfScope: "webui",
    text: {
      formatErrorMessage: (detail) => i18n.t("runtime.error", { detail }),
      describeError: (error) => String(error),
      cancelledSuffix: () => `\n\n*[${i18n.t("runtime.cancelled")}]*`,
      cancelled: () => i18n.t("runtime.cancelled"),
      toolIncomplete: () => i18n.t("runtime.toolIncomplete"),
      streamInterrupted: () => i18n.t("runtime.streamInterrupted"),
      toolResultSummary: (data) =>
        data.success ? undefined : summarizeToolFailure(data.result ?? ""),
      settleSummary: summarizeToolFailure,
    },
    behavior: {
      settleToolsOnDone: true,
      dropRunningToolsOnStop: false,
      coalesceAnnotations: true,
      drainAfterLocalCommands: false,
      cancelOnUnmount: true,
      captureUnflushedTextOnStop: false,
      flushReasoningOnStop: true,
      awaitTurnCompletion: true,
    },
    interceptCommand: async (trimmed, helpers) => {
      if (trimmed === "/clear") {
        try {
          await transport.clear?.(sessionId);
          helpers.resetConversation();
        } catch (error) {
          helpers.appendMessage("assistant", i18n.t("runtime.error", { detail: String(error) }), "e");
        }
        return true;
      }
      if (trimmed === "/help" || trimmed === "/h") {
        helpers.appendMessage(
          "assistant",
          `**${i18n.t("runtime.commands")}**\n\n${formatSlashCommandHelp("web", i18n.language === "en-US" ? "en-US" : "zh-CN")}`,
          "sys",
        );
        return true;
      }
      return false;
    },
  });
}
