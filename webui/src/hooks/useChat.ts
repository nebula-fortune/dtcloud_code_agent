import { useMemo } from "react";
import { useChatCore } from "@dtcloud/shared-ui/hooks/useChatCore";
import { formatSlashCommandHelp } from "@dtcloud/shared-ui/lib/slashCommands";
import { createSseChatTransport } from "../lib/chatTransport";
import { createCheckpoint, listCheckpoints, restoreCheckpoint, startWatch, stopWatch, watchStatus } from "../lib/api";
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
      if (trimmed === "/checkpoint" || trimmed.startsWith("/checkpoint ")) {
        // /checkpoint [new <摘要>|list|restore <id>]：本地命令，直接调 API
        // 并把结果渲染为 assistant 消息，不进入大模型流程。
        const args = trimmed.slice("/checkpoint".length).trim();
        try {
          let text: string;
          if (args === "" || args === "list") {
            const entries = await listCheckpoints(sessionId);
            text = entries.length
              ? [i18n.t("runtime.checkpointListTitle"),
                  ...entries.map((e) => `- \`${e.id}\` ${e.ts} — ${e.summary}`),
                  i18n.t("runtime.checkpointRestoreHint")].join("\n")
              : i18n.t("runtime.checkpointEmpty");
          } else if (args.startsWith("restore ")) {
            const id = args.slice("restore ".length).trim();
            const entry = await restoreCheckpoint(sessionId, id, true);
            text = i18n.t("runtime.checkpointRestored", { id: entry.id, summary: entry.summary });
          } else {
            const summary = args.startsWith("new ") ? args.slice(4).trim() : args;
            const entry = await createCheckpoint(sessionId, summary);
            text = i18n.t("runtime.checkpointCreated", { id: entry.id, summary: entry.summary });
          }
          helpers.appendMessage("assistant", text, "cp");
        } catch (error) {
          helpers.appendMessage("assistant", i18n.t("runtime.error", { detail: String(error) }), "e");
        }
        return true;
      }
      if (trimmed === "/watch" || trimmed.startsWith("/watch ")) {
        // /watch <命令> | /watch off | /watch status：本地命令直调 API。
        const args = trimmed.slice("/watch".length).trim();
        try {
          let text: string;
          if (args === "off") {
            await stopWatch(sessionId);
            text = i18n.t("runtime.watchStopped");
          } else if (args === "" || args === "status") {
            const status = await watchStatus();
            text = status.active
              ? [i18n.t("runtime.watchActive", { command: status.command }),
                  ...status.runs.map((r) =>
                    r.error
                      ? i18n.t("runtime.watchRunError", { seq: r.seq, error: r.error })
                      : i18n.t("runtime.watchRun", { seq: r.seq, status: r.passed ? "✅" : "❌", secs: r.elapsed_secs.toFixed(1) })),
                ].join("\n")
              : i18n.t("runtime.watchIdle");
          } else {
            const started = await startWatch(sessionId, args);
            text = started.replaced
              ? i18n.t("runtime.watchReplaced", { command: started.command })
              : i18n.t("runtime.watchStarted", { command: started.command });
          }
          helpers.appendMessage("assistant", text, "wt");
        } catch (error) {
          helpers.appendMessage("assistant", i18n.t("runtime.error", { detail: String(error) }), "e");
        }
        return true;
      }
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
