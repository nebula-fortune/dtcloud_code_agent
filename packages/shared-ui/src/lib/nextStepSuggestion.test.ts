import { describe, expect, it } from "vitest";
import { nextStepSuggestion, type TurnEndSignal } from "./nextStepSuggestion";
import type { TurnCommand, TurnSummary } from "../types/turn";

function summary(files: number, commands: TurnCommand[]): TurnSummary {
  return {
    duration_ms: 1000,
    rounds: 1,
    tool_calls: commands.length,
    prompt_tokens: 100,
    completion_tokens: 10,
    cached_tokens: 0,
    files_changed: Array.from({ length: files }, (_, i) => `src/file${i}.rs`),
    commands,
  } as TurnSummary;
}

function cmd(command: string, success: boolean, is_test: boolean): TurnCommand {
  return { command, success, is_test } as TurnCommand;
}

function signal(
  status: TurnEndSignal["status"],
  summary: TurnSummary | null = null,
  lastPrompt?: string,
): TurnEndSignal {
  return { status, summary, lastPrompt };
}

describe("nextStepSuggestion", () => {
  it("cancelled references the interrupted task", () => {
    const s = nextStepSuggestion(
      signal("cancelled", null, "把 config 模块拆成独立 crate"),
    )!;
    expect(s).toContain("继续刚才未完成的任务");
    expect(s).toContain("把 config 模块");
  });

  it("failed turn suggests fixing the error", () => {
    expect(
      nextStepSuggestion(signal("failed", summary(1, []))),
    ).toBe("分析上面的错误并修复问题");
  });

  it("a failed shell command wins over the verify suggestion", () => {
    const s = signal("completed", summary(3, [cmd("npm test", true, true), cmd("make", false, false)]));
    expect(nextStepSuggestion(s)).toBe("分析上面失败命令的输出并修复问题");
  });

  it("unverified edits suggest running the tests", () => {
    const s = signal("completed", summary(3, [cmd("git status", true, false)]));
    expect(nextStepSuggestion(s)).toBe("运行测试，验证以上修改");
  });

  it("many changed files suggest a diff review first", () => {
    const s = signal("completed", summary(8, []))!;
    expect(nextStepSuggestion(s)).toContain("/diff");
  });

  it("verified small turns and plain QA are silent", () => {
    expect(
      nextStepSuggestion(signal("completed", summary(2, [cmd("cargo test", true, true)]))),
    ).toBeNull();
    expect(nextStepSuggestion(signal("completed", summary(0, [])))).toBeNull();
  });

  it("completed without a summary is silent; long prompts stay within the cap", () => {
    expect(nextStepSuggestion(signal("completed", null))).toBeNull();
    const long = "测".repeat(100);
    const s = nextStepSuggestion(signal("cancelled", null, long))!;
    // 取消路径 prompt 已限 40 字：整句不超上限（Rust 侧同一约束）。
    expect([...s].length).toBeLessThanOrEqual(80);
  });
});
