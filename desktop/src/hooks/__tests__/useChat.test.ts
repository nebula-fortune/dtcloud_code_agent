import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook, act, waitFor } from "@testing-library/react";

// 可控 mock：tauriQaLookup 默认未命中（返回 null），命中测试用 mockResolvedValueOnce
type QaHit = { question: string; answer: string; matched: "exact" | "contains" };
const qaLookupMock = vi.fn<(q: string) => Promise<QaHit | null>>(async () => null);

// ── Mock tauri 模块（含 invoke 和 listen）──
// 测试覆盖：斜杠命令精确解析、流式消息合并、stop 保存部分输出、cancel 调用。
type ChatHandler = (event: { event_type: string; data: string }) => void;
let capturedChatHandler: ChatHandler | null = null;
let chatSendMock: ReturnType<typeof vi.fn>;
let chatRegenerateMock: ReturnType<typeof vi.fn>;
let chatCancelMock: ReturnType<typeof vi.fn>;
let workspaceFingerprintMock: ReturnType<typeof vi.fn>;

vi.mock("../../lib/tauri", () => ({
  tauriChatSend: (...args: unknown[]) => chatSendMock(...args),
  tauriChatRegenerate: (...args: unknown[]) => chatRegenerateMock(...args),
  tauriChatCancel: (...args: unknown[]) => chatCancelMock(...args),
  onChatEvent: async (handler: ChatHandler) => {
    capturedChatHandler = handler;
    return () => { capturedChatHandler = null; };
  },
  tauriReadFile: async () => "",
  tauriGetModelConfig: async () => ({ defaultModel: "deepseek", activeModel: "deepseek/deepseek-chat", providers: [] }),
  tauriSwitchModel: async (name: string) => `已切换到 ${name}`,
  tauriCheckDtcloudEnvironment: async () => ({ dtcloud_installed: true, db_available: false, db_running: false, db_ready: false, venv_ok: false }),
  tauriDtcloudCreateModule: async (name: string) => `/tmp/${name}`,
  tauriDtcloudDeleteModule: async () => undefined,
  tauriDtcloudListModules: async () => [],
  // 本地问答库：默认未命中（让消息走 tauriChatSend），命中测试由 qaLookupMock 控制
  tauriQaLookup: (q: string) => qaLookupMock(q),
  tauriQaRecordPending: async () => undefined,
  tauriWorkspaceFingerprint: (...args: unknown[]) => workspaceFingerprintMock(...args),
  // 会话线程：返回空 id 让 useChat 保持 undefined，避免测试里额外触发历史回放。
  tauriActiveSessionId: async () => "",
  tauriSessionOpen: async () => [],
  tauriSessionNew: async () => "sess-new",
  tauriChatHistory: async () => [],
}));

import { useChat } from "../useChat";

beforeEach(() => {
  capturedChatHandler = null;
  chatSendMock = vi.fn(async () => undefined);
  chatRegenerateMock = vi.fn(async () => undefined);
  chatCancelMock = vi.fn(async () => undefined);
  workspaceFingerprintMock = vi.fn(async () => "workspace-v1");
  // 重置问答库 mock：默认未命中
  qaLookupMock.mockReset();
  qaLookupMock.mockResolvedValue(null);
});

describe("useChat - 斜杠命令精确解析", () => {
  it("/modeling 不应被识别为 /model 命令", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("/modeling something");
    });

    // 由于 /modeling 不匹配任何命令，会作为普通消息发送给 tauriChatSend
    expect(chatSendMock).toHaveBeenCalledTimes(1);
    expect(chatSendMock.mock.calls[0]![0]).toContain("/modeling something");
  });

  it("/model 精确匹配并切换", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("/model deepseek/deepseek-chat");
    });

    // 不应触发 chatSend（命令拦截后直接返回）
    expect(chatSendMock).not.toHaveBeenCalled();
    // 最后一条消息应是切换成功的 i18n key（测试环境 t() 返回 key 本身）
    const last = result.current.messages.at(-1);
    expect(last?.content).toContain("chat.cmd.model.switched");
  });

  it("/clear 清空对话", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("/clear");
    });

    expect(chatSendMock).not.toHaveBeenCalled();
    // 清空后只剩一条系统消息，内容为 i18n key
    expect(result.current.messages).toHaveLength(1);
    expect(result.current.messages[0]!.content).toBe("chat.cmd.clear.done");
  });

  it("/help 显示帮助", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("/help");
    });

    expect(chatSendMock).not.toHaveBeenCalled();
    expect(result.current.messages.at(-1)?.content).toContain("chat.cmd.help.title");
  });
});

describe("useChat - 流式消息合并", () => {
  it("text 事件累加到 currentAssistant，done 落库为消息", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      // send 内部会注册 onChatEvent handler
      await result.current.send("你好");
    });
    expect(chatSendMock).toHaveBeenCalledWith("你好", "build", undefined, undefined);

    // 模拟后端推送 text 片段
    expect(capturedChatHandler).not.toBeNull();
    await act(async () => {
      capturedChatHandler!({ event_type: "text", data: "Hello " });
      capturedChatHandler!({ event_type: "text", data: "World" });
    });
    // text delta 走 rAF 合帧，flush 一帧后 currentAssistant 才更新
    await act(async () => {
      await new Promise((r) => requestAnimationFrame(r));
    });
    expect(result.current.currentAssistant).toBe("Hello World");
    expect(result.current.turnStatus).toBe("running");
    expect(result.current.streaming).toBe(true);

    // 推送 done
    await act(async () => {
      capturedChatHandler!({ event_type: "done", data: "" });
    });
    expect(result.current.streaming).toBe(false);
    expect(result.current.turnStatus).toBe("completed");
    expect(result.current.currentAssistant).toBe("");
    // 应有 user 消息 + assistant 消息
    const assistantMsgs = result.current.messages.filter((m) => m.role === "assistant");
    expect(assistantMsgs.length).toBeGreaterThan(0);
    expect(assistantMsgs.at(-1)?.content).toBe("Hello World");
  });

  it("保留 done 前收到的本轮摘要", async () => {
    const { result } = renderHook(() => useChat());
    await act(async () => {
      await result.current.send("运行测试");
    });

    const summary = {
      duration_ms: 1_200,
      rounds: 2,
      tool_calls: 1,
      prompt_tokens: 800,
      completion_tokens: 200,
      cached_tokens: 400,
      files_changed: ["src/agent.rs"],
      commands: [{ command: "cargo test -p core", success: true, is_test: true }],
    };
    await act(async () => {
      capturedChatHandler!({ event_type: "turn_summary", data: JSON.stringify(summary) });
      capturedChatHandler!({ event_type: "done", data: "" });
    });

    expect(result.current.turnSummary).toEqual(summary);
  });

  it("error 事件添加错误消息并结束流式", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("hi");
    });
    await act(async () => {
      capturedChatHandler!({ event_type: "error", data: "boom" });
    });
    expect(result.current.streaming).toBe(false);
    expect(result.current.turnStatus).toBe("failed");
    const last = result.current.messages.at(-1);
    expect(last?.content).toContain("chat.errorPrefix");
  });

  it("error 事件会终止仍在运行的工具状态", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("run");
    });
    await act(async () => {
      capturedChatHandler!({ event_type: "tool_call", data: JSON.stringify({ id: "call-error", name: "shell" }) });
      capturedChatHandler!({ event_type: "error", data: "connection lost" });
    });

    expect(result.current.toolAnnotations).toEqual([expect.objectContaining({
      id: "call-error",
      type: "result",
      success: false,
      summary: "connection lost",
    })]);
  });

  it("失败后通过重新生成重跑上一轮（不重复追加 user 消息）", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("检查失败原因");
    });
    await act(async () => {
      capturedChatHandler!({ event_type: "error", data: "temporary failure" });
    });
    await act(async () => {
      result.current.retryLastTurn();
      result.current.retryLastTurn();
    });

    await waitFor(() => expect(chatRegenerateMock).toHaveBeenCalledTimes(1));
    expect(chatRegenerateMock).toHaveBeenCalledWith("build");
    expect(chatSendMock).toHaveBeenCalledTimes(1);
    expect(result.current.turnStatus).toBe("running");
  });

  it("按 call id 原位更新工具结果并保留耗时与错误摘要", async () => {
    const now = vi.spyOn(Date, "now");
    now.mockReturnValueOnce(1_000);
    const { result } = renderHook(() => useChat());
    const nextFrame = () => act(async () => {
      await new Promise((r) => requestAnimationFrame(r));
    });

    await act(async () => {
      await result.current.send("运行测试");
    });
    now.mockReturnValueOnce(2_500);
    await act(async () => {
      capturedChatHandler!({ event_type: "tool_call", data: JSON.stringify({ id: "call-1", name: "shell" }) });
    });
    // 工具注释走 rAF 合帧，flush 一帧后才可读。
    await nextFrame();
    expect(result.current.toolAnnotations).toEqual([expect.objectContaining({
      id: "call-1",
      label: "shell",
      type: "call",
      startedAt: 2_500,
    })]);

    now.mockReturnValueOnce(4_000);
    await act(async () => {
      capturedChatHandler!({
        event_type: "tool_result",
        data: JSON.stringify({ id: "call-1", name: "shell", success: false, summary: "测试失败" }),
      });
    });
    await nextFrame();
    expect(result.current.toolAnnotations).toHaveLength(1);
    expect(result.current.toolAnnotations[0]).toEqual(expect.objectContaining({
      id: "call-1",
      type: "result",
      success: false,
      durationMs: 1_500,
      summary: "测试失败",
    }));

    await act(async () => {
      capturedChatHandler!({ event_type: "done", data: "" });
    });
    // done 会同步提交权威快照：紧邻 done 的最后一帧工具结果不丢。
    expect(result.current.toolAnnotations).toHaveLength(1);
    now.mockRestore();
  });

  it("紧邻 done 的工具结果在合帧模式下不丢失", async () => {
    const { result } = renderHook(() => useChat());
    await act(async () => {
      await result.current.send("运行测试");
    });
    await act(async () => {
      capturedChatHandler!({ event_type: "tool_call", data: JSON.stringify({ id: "call-final", name: "shell" }) });
      capturedChatHandler!({
        event_type: "tool_result",
        data: JSON.stringify({ id: "call-final", name: "shell", success: true, summary: "ok" }),
      });
      // 不等任何帧，立刻 done——挂起的合帧提交必须被 done 的同步提交接管。
      capturedChatHandler!({ event_type: "done", data: "" });
    });
    expect(result.current.toolAnnotations).toEqual([expect.objectContaining({
      id: "call-final",
      type: "result",
      success: true,
      summary: "ok",
    })]);
  });
});

describe("useChat - 本地问答库拦截", () => {
  it("命中本地问答库时不调用 tauriChatSend，直接本地回复", async () => {
    // 让 lookup 返回命中
    qaLookupMock.mockResolvedValueOnce({
      question: "你好",
      answer: "本地回复：你好！",
      matched: "exact" as const,
    });

    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("你好");
    });

    // 不应走大模型
    expect(chatSendMock).not.toHaveBeenCalled();
    // 应有 user + assistant 两条新消息，且 assistant 内容是本地回复
    const lastMsg = result.current.messages.at(-1);
    expect(lastMsg?.role).toBe("assistant");
    expect(lastMsg?.content).toContain("本地回复");
  });

  it("未命中时不影响正常发送（走 tauriChatSend）", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("写一个复杂的排序算法");
    });

    // 未命中，应正常发送给大模型
    expect(chatSendMock).toHaveBeenCalledTimes(1);
  });
});

describe("useChat - stop 保存部分输出", () => {
  it("调用 stop 时把已收到的片段作为 assistant 消息保存（带 [已取消]）", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("写一段代码");
    });
    await act(async () => {
      capturedChatHandler!({ event_type: "text", data: "部分代码" });
    });

    await act(async () => {
      await result.current.stop();
    });

    expect(chatCancelMock).toHaveBeenCalled();
    expect(result.current.streaming).toBe(false);
    expect(result.current.turnStatus).toBe("cancelled");
    const cancelled = result.current.messages.at(-1);
    expect(cancelled?.content).toContain("部分代码");
    expect(cancelled?.content).toContain("chat.cancelled");
  });

  it("stop 时若无任何片段，不添加空 assistant 消息", async () => {
    const { result } = renderHook(() => useChat());

    const before = result.current.messages.length;
    await act(async () => {
      await result.current.send("你好");
    });
    await act(async () => {
      await result.current.stop();
    });
    // 仅新增 user 消息，不应增加空的 assistant 消息
    expect(result.current.messages.length).toBe(before + 1);
  });
});

describe("useChat - 连续消息队列", () => {
  it("当前回复结束后按 FIFO 自动发送下一条", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("第一条");
    });
    await act(async () => {
      await result.current.send("第二条");
      await result.current.send("第三条");
    });

    expect(chatSendMock).toHaveBeenCalledTimes(1);
    expect(result.current.pendingQueue.map((m) => m.text)).toEqual(["第二条", "第三条"]);

    await act(async () => {
      capturedChatHandler!({ event_type: "done", data: "" });
    });

    await waitFor(() => expect(chatSendMock).toHaveBeenCalledTimes(2));
    expect(chatSendMock).toHaveBeenNthCalledWith(2, "第二条", "build", undefined, undefined);
    expect(result.current.pendingQueue.map((m) => m.text)).toEqual(["第三条"]);
  });

  it("可以移除尚未执行的消息", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("当前任务");
      await result.current.send("保留");
      await result.current.send("移除");
    });
    act(() => result.current.removeFromQueue(1));

    expect(result.current.pendingQueue.map((m) => m.text)).toEqual(["保留"]);
  });

  it("本地命令完成后继续排空后续消息", async () => {
    const { result } = renderHook(() => useChat());

    await act(async () => {
      await result.current.send("当前任务");
      await result.current.send("/help");
      await result.current.send("命令后的任务");
    });
    await act(async () => {
      capturedChatHandler!({ event_type: "done", data: "" });
    });

    await waitFor(() => expect(chatSendMock).toHaveBeenCalledTimes(2));
    expect(chatSendMock).toHaveBeenNthCalledWith(2, "命令后的任务", "build", undefined, undefined);
    expect(result.current.pendingQueue).toEqual([]);
  });
});

describe("useChat - Plan 到 Build 交接", () => {
  it("规划完成后生成带工作区基线的可审阅产物", async () => {
    const { result } = renderHook(() => useChat("plan"));
    await act(async () => {
      await result.current.send("设计登录流程");
    });

    expect(workspaceFingerprintMock).toHaveBeenCalledTimes(1);
    expect(chatSendMock).toHaveBeenCalledWith("设计登录流程", "plan", undefined, undefined);
    await act(async () => {
      capturedChatHandler!({ event_type: "text", data: "## 方案\n修改登录模块" });
      capturedChatHandler!({ event_type: "done", data: "" });
    });

    expect(result.current.planArtifact).toEqual(expect.objectContaining({
      content: "## 方案\n修改登录模块",
      workspaceFingerprint: "workspace-v1",
      status: "ready",
    }));
  });

  it("应用前发现工作区变化时标记过期且不进入构建", async () => {
    const onModeChange = vi.fn();
    const { result } = renderHook(() => useChat("plan", onModeChange));
    await act(async () => {
      await result.current.send("设计登录流程");
    });
    await act(async () => {
      capturedChatHandler!({ event_type: "text", data: "计划内容" });
      capturedChatHandler!({ event_type: "done", data: "" });
    });
    workspaceFingerprintMock.mockResolvedValueOnce("workspace-v2");

    await act(async () => {
      await result.current.applyPlan();
    });

    expect(result.current.planArtifact?.status).toBe("stale");
    expect(onModeChange).not.toHaveBeenCalled();
    expect(chatSendMock).toHaveBeenCalledTimes(1);
  });

  it("基线未变化时携带指纹原子切换到构建模式", async () => {
    const onModeChange = vi.fn();
    const { result } = renderHook(() => useChat("plan", onModeChange));
    await act(async () => {
      await result.current.send("设计登录流程");
    });
    await act(async () => {
      capturedChatHandler!({ event_type: "text", data: "计划内容" });
      capturedChatHandler!({ event_type: "done", data: "" });
    });

    await act(async () => {
      await result.current.applyPlan();
    });

    expect(onModeChange).toHaveBeenCalledWith("build");
    expect(chatSendMock).toHaveBeenNthCalledWith(
      2,
      expect.stringContaining("计划内容"),
      "build",
      "workspace-v1",
      undefined,
    );
  });

  it("后端返回 plan_stale 错误码时标记产物过期", async () => {
    const onModeChange = vi.fn();
    const { result } = renderHook(() => useChat("plan", onModeChange));
    await act(async () => {
      await result.current.send("设计登录流程");
    });
    await act(async () => {
      capturedChatHandler!({ event_type: "text", data: "计划内容" });
      capturedChatHandler!({ event_type: "done", data: "" });
    });
    // 模拟应用时后端指纹校验失败：错误携带结构化错误码前缀。
    chatSendMock.mockRejectedValueOnce(new Error("[plan_stale] 计划上下文已过期：工作区已变化"));

    await act(async () => {
      await result.current.applyPlan();
    });
    await waitFor(() => expect(result.current.planArtifact?.status).toBe("stale"));
    // 错误消息走了 error 展示路径（测试环境 t() 返回 key 本身，不插值），
    // 剥离逻辑保证错误码不外露。
    const last = result.current.messages.at(-1);
    expect(last?.content).toContain("chat.errorPrefix");
    expect(last?.content).not.toContain("[plan_stale]");
  });
});
