import { describe, it, expect, vi, beforeEach } from "vitest";
import { renderHook, act, waitFor } from "@testing-library/react";

// ── Mock tauri 模块（含 invoke 和 listen）──
// 测试覆盖：斜杠命令精确解析、流式消息合并、stop 保存部分输出、cancel 调用。
type ChatHandler = (event: { event_type: string; data: string }) => void;
let capturedChatHandler: ChatHandler | null = null;
let chatSendMock: ReturnType<typeof vi.fn>;
let chatCancelMock: ReturnType<typeof vi.fn>;

vi.mock("../../lib/tauri", () => ({
  tauriChatSend: (...args: unknown[]) => chatSendMock(...args),
  tauriChatCancel: (...args: unknown[]) => chatCancelMock(...args),
  tauriChatHistory: async () => [],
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
}));

import { useChat } from "../useChat";

beforeEach(() => {
  capturedChatHandler = null;
  chatSendMock = vi.fn(async () => undefined);
  chatCancelMock = vi.fn(async () => undefined);
});

describe("useChat - 斜杠命令精确解析", () => {
  it("/modeling 不应被识别为 /model 命令", async () => {
    const { result } = renderHook(() => useChat());
    await waitFor(() => expect(result.current.historyLoading).toBe(false));

    await act(async () => {
      await result.current.send("/modeling something");
    });

    // 由于 /modeling 不匹配任何命令，会作为普通消息发送给 tauriChatSend
    expect(chatSendMock).toHaveBeenCalledTimes(1);
    expect(chatSendMock.mock.calls[0]![0]).toContain("/modeling something");
  });

  it("/model 精确匹配并切换", async () => {
    const { result } = renderHook(() => useChat());
    await waitFor(() => expect(result.current.historyLoading).toBe(false));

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
    await waitFor(() => expect(result.current.historyLoading).toBe(false));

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
    await waitFor(() => expect(result.current.historyLoading).toBe(false));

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
    await waitFor(() => expect(result.current.historyLoading).toBe(false));

    await act(async () => {
      // send 内部会注册 onChatEvent handler
      await result.current.send("你好");
    });
    expect(chatSendMock).toHaveBeenCalledWith("你好");

    // 模拟后端推送 text 片段
    expect(capturedChatHandler).not.toBeNull();
    act(() => {
      capturedChatHandler!({ event_type: "text", data: "Hello " });
      capturedChatHandler!({ event_type: "text", data: "World" });
    });
    expect(result.current.currentAssistant).toBe("Hello World");
    expect(result.current.streaming).toBe(true);

    // 推送 done
    act(() => {
      capturedChatHandler!({ event_type: "done", data: "" });
    });
    expect(result.current.streaming).toBe(false);
    expect(result.current.currentAssistant).toBe("");
    // 应有 user 消息 + assistant 消息
    const assistantMsgs = result.current.messages.filter((m) => m.role === "assistant");
    expect(assistantMsgs.length).toBeGreaterThan(0);
    expect(assistantMsgs.at(-1)?.content).toBe("Hello World");
  });

  it("error 事件添加错误消息并结束流式", async () => {
    const { result } = renderHook(() => useChat());
    await waitFor(() => expect(result.current.historyLoading).toBe(false));

    await act(async () => {
      await result.current.send("hi");
    });
    act(() => {
      capturedChatHandler!({ event_type: "error", data: "boom" });
    });
    expect(result.current.streaming).toBe(false);
    const last = result.current.messages.at(-1);
    expect(last?.content).toContain("chat.errorPrefix");
  });
});

describe("useChat - stop 保存部分输出", () => {
  it("调用 stop 时把已收到的片段作为 assistant 消息保存（带 [已取消]）", async () => {
    const { result } = renderHook(() => useChat());
    await waitFor(() => expect(result.current.historyLoading).toBe(false));

    await act(async () => {
      await result.current.send("写一段代码");
    });
    act(() => {
      capturedChatHandler!({ event_type: "text", data: "部分代码" });
    });

    await act(async () => {
      await result.current.stop();
    });

    expect(chatCancelMock).toHaveBeenCalled();
    expect(result.current.streaming).toBe(false);
    const cancelled = result.current.messages.at(-1);
    expect(cancelled?.content).toContain("部分代码");
    expect(cancelled?.content).toContain("chat.cancelled");
  });

  it("stop 时若无任何片段，不添加空 assistant 消息", async () => {
    const { result } = renderHook(() => useChat());
    await waitFor(() => expect(result.current.historyLoading).toBe(false));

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
