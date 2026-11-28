/**
 * 「下一步建议」规则引擎（TS 镜像，对标 MiniMax Code prompt suggestions）。
 *
 * 与 Rust 侧 `tui/app/suggestion.rs::next_suggestion` 同一套规则（首中即返、
 * 无动作不噪声）：取消 → 继续刚才的任务；失败 → 修错；最后一条命令失败 →
 * 修命令；改了文件未验证 → 跑测试；改动多 → 先 /diff。建议只做**占位**
 * （placeholder 灰显 + Tab 填入），不自动发送——自动驾驶仅 TUI 侧存在。
 */

import type { TurnCommand, TurnStatus, TurnSummary } from "../types/turn";

/** 建议文本长度上限（字符）：超限按字符边界截断加省略号。 */
const MAX_SUGGESTION_CHARS = 80;

/** 「改动较多」的文件数阈值：超过它优先推荐先通览再动手。 */
const MANY_FILES_CHANGED = 8;

/** 一次 turn 落定后的可用信号（与 core 的 TurnStatus/TurnSummary 同形）。 */
export interface TurnEndSignal {
  status: TurnStatus | null;
  summary: TurnSummary | null;
  /** 上一条用户输入（取消时引用它生成「继续刚才的任务」）。 */
  lastPrompt?: string | null;
}

/** 从本轮结果推导下一条建议；null = 无建议（无动作不噪声）。 */
export function nextStepSuggestion(signal: TurnEndSignal): string | null {
  if (signal.status === "cancelled") {
    const task = signal.lastPrompt?.trim();
    if (!task) return "继续刚才未完成的任务";
    const head = task.slice(0, 40);
    const ellipsis = task.length > 40 ? "…" : "";
    return truncate(`继续刚才未完成的任务：${head}${ellipsis}`);
  }
  if (signal.status === "failed") {
    return "分析上面的错误并修复问题";
  }
  const summary = signal.summary;
  if (!summary) return null;
  const commands: TurnCommand[] = summary.commands ?? [];
  const lastCommand = commands[commands.length - 1];
  if (lastCommand && !lastCommand.success) {
    return "分析上面失败命令的输出并修复问题";
  }
  const files = summary.files_changed?.length ?? 0;
  if (files === 0) return null;
  const verified = commands.some((c) => c.success && c.is_test);
  if (files >= MANY_FILES_CHANGED) {
    const note = verified ? "" : "，随后跑测试验证";
    return truncate(`改动较多，先用 /diff 通览全部修改${note}`);
  }
  if (!verified) return "运行测试，验证以上修改";
  return null;
}

/** 按字符边界截断到上限，超限加省略号。 */
function truncate(text: string): string {
  if ([...text].length <= MAX_SUGGESTION_CHARS) return text;
  let head = "";
  let count = 0;
  for (const ch of text) {
    if (count >= MAX_SUGGESTION_CHARS) {
      head += "…";
      break;
    }
    head += ch;
    count += 1;
  }
  return head;
}
