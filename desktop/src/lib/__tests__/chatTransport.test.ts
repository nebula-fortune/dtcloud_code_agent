import { describe, expect, it, vi } from "vitest";
import { isForeignEvent } from "../chatTransport";

// chatTransport 在模块顶层引入 ./tauri；测试只测纯判定函数，把 IPC 打桩掉即可。
vi.mock("../tauri", () => ({
  tauriChatSend: vi.fn(),
  tauriChatRegenerate: vi.fn(),
  tauriChatCancel: vi.fn(),
  tauriChatHistory: vi.fn(async () => []),
  tauriChatPendingTurn: vi.fn(async () => null),
  tauriChatResumeTurn: vi.fn(async () => false),
  onChatEvent: vi.fn(async () => () => {}),
}));

const ev = (sessionId?: string) =>
  ({ event_type: "text", data: "hi", session_id: sessionId }) as never;

describe("isForeignEvent", () => {
  it("放行本会话的事件", () => {
    expect(isForeignEvent(ev("s1"), "s1")).toBe(false);
  });

  it("丢弃别的会话的事件", () => {
    // 并行（3b）后两轮同时跑：不拦就会把 A 的 token 流水画进 B 的对话。
    expect(isForeignEvent(ev("s1"), "s2")).toBe(true);
  });

  it("信封缺 session_id 时放行（老后端 / 共享 daemon）", () => {
    // 宁可多渲染：字段缺失不该导致整轮事件被丢。
    expect(isForeignEvent(ev(undefined), "s1")).toBe(false);
  });

  it("调用方没有期望会话时不做过滤", () => {
    expect(isForeignEvent(ev("s1"), undefined)).toBe(false);
    expect(isForeignEvent(ev("s1"), "")).toBe(false);
  });
});
