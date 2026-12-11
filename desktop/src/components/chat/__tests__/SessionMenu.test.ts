import { describe, expect, it, vi } from "vitest";
import { statusLabelKey } from "../SessionMenu";

// SessionMenu 顶层引入了 IPC 与 session 列表 hook；这里只测纯映射，打桩即可。
vi.mock("../../../lib/tauri", () => ({
  tauriSessionRuntimeList: vi.fn(async () => []),
}));
vi.mock("../../../hooks/useSessions", () => ({
  useSessions: () => ({ sessions: [], loading: false, refresh: vi.fn() }),
}));

describe("statusLabelKey", () => {
  it("映射四种有信息量的运行态", () => {
    expect(statusLabelKey("running")).toBe("chat.sessions.status.running");
    expect(statusLabelKey("queued")).toBe("chat.sessions.status.queued");
    expect(statusLabelKey("done")).toBe("chat.sessions.status.done");
    expect(statusLabelKey("failed")).toBe("chat.sessions.status.failed");
  });

  it("idle 与未知状态不显示徽标", () => {
    // 没有在跑、也没有终态时画一个「空闲」标签只是噪声；未知状态同理，
    // 不认识的字符串不该被当成某个确定状态渲染出来。
    expect(statusLabelKey("idle")).toBeNull();
    expect(statusLabelKey(undefined)).toBeNull();
    expect(statusLabelKey("something-else")).toBeNull();
  });
});
