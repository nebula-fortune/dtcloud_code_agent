import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(),
  minimize: vi.fn(),
  toggleMaximize: vi.fn(),
  close: vi.fn(),
  checkUpdate: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    minimize: mocks.minimize,
    toggleMaximize: mocks.toggleMaximize,
    close: mocks.close,
  }),
}));
vi.mock("@tauri-apps/plugin-updater", () => ({ check: mocks.checkUpdate }));

import {
  checkForUpdate,
  RUNTIME_UNAVAILABLE_CODE,
  isTaskEventPayload,
  isSubagentEventPayload,
  onChatEvent,
  onTerminalOutput,
  tauriGetDaemonAutostart,
  tauriReadFile,
  tauriRenameFile,
  tauriSetDaemonAutostart,
  tauriTerminalCreate,
  tauriTerminalKill,
  tauriTerminalWrite,
  windowClose,
  windowMinimize,
  windowToggleMaximize,
  tauriResourceStats,
} from "./tauri";

function setRuntime(available: boolean) {
  const host = window as unknown as { __TAURI_INTERNALS__?: unknown };
  if (available) host.__TAURI_INTERNALS__ = {};
  else delete host.__TAURI_INTERNALS__;
}

describe("Tauri adapter", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    setRuntime(true);
  });

  it("rejects native commands consistently outside the desktop runtime", async () => {
    setRuntime(false);
    await expect(tauriReadFile("/tmp/a.txt")).rejects.toMatchObject({
      code: RUNTIME_UNAVAILABLE_CODE,
      message: "Tauri runtime unavailable",
    });
    await expect(onChatEvent(vi.fn())).rejects.toMatchObject({ code: RUNTIME_UNAVAILABLE_CODE });
    expect(mocks.invoke).not.toHaveBeenCalled();
    expect(mocks.listen).not.toHaveBeenCalled();
  });

  it("distinguishes unsupported runtimes from desktop update failures", async () => {
    setRuntime(false);
    await expect(checkForUpdate()).resolves.toBeNull();
    expect(mocks.checkUpdate).not.toHaveBeenCalled();

    setRuntime(true);
    const failure = new Error("update service unavailable");
    mocks.checkUpdate.mockRejectedValueOnce(failure);
    await expect(checkForUpdate()).rejects.toBe(failure);
  });

  it("maps file and terminal arguments to the native command contract", async () => {
    mocks.invoke.mockResolvedValue(undefined);
    await tauriRenameFile("old.txt", "new.txt");
    await tauriTerminalCreate();
    await tauriTerminalWrite(7, "pwd\n");
    await tauriTerminalKill(7);

    expect(mocks.invoke).toHaveBeenNthCalledWith(1, "rename_file", { oldPath: "old.txt", newPath: "new.txt" });
    expect(mocks.invoke).toHaveBeenNthCalledWith(2, "terminal_create", { cwd: null });
    expect(mocks.invoke).toHaveBeenNthCalledWith(3, "terminal_write", { id: 7, data: "pwd\n" });
    expect(mocks.invoke).toHaveBeenNthCalledWith(4, "terminal_kill", { id: 7 });
  });

  it("maps daemon autostart calls to the native command contract", async () => {
    mocks.invoke.mockResolvedValue(undefined);
    await tauriGetDaemonAutostart();
    await tauriSetDaemonAutostart(true, "D:\\work\\project");
    await tauriSetDaemonAutostart(false, null);

    expect(mocks.invoke).toHaveBeenNthCalledWith(1, "get_daemon_autostart", undefined);
    expect(mocks.invoke).toHaveBeenNthCalledWith(2, "set_daemon_autostart", {
      enabled: true,
      projectPath: "D:\\work\\project",
    });
    expect(mocks.invoke).toHaveBeenNthCalledWith(3, "set_daemon_autostart", {
      enabled: false,
      projectPath: null,
    });
  });

  it("preserves native command failures for the UI to display", async () => {
    const failure = new Error("permission denied");
    mocks.invoke.mockRejectedValueOnce(failure);
    await expect(tauriReadFile("/root/secret")).rejects.toBe(failure);
  });

  it("maps the resource panel call to the native command contract", async () => {
    const snapshot = { source: "app", running: true, pid: 1 };
    mocks.invoke.mockResolvedValueOnce(snapshot);
    await expect(tauriResourceStats()).resolves.toBe(snapshot);
    expect(mocks.invoke).toHaveBeenCalledWith("resource_stats", undefined);
  });

  it("unwraps event payloads and returns the native unsubscribe function", async () => {
    const unsubscribe = vi.fn();
    mocks.listen.mockImplementation(async (_name: string, callback: (event: { payload: unknown }) => void) => {
      callback({ payload: { id: 3, data: "output" } });
      return unsubscribe;
    });
    const handler = vi.fn();

    await expect(onTerminalOutput(handler)).resolves.toBe(unsubscribe);
    expect(mocks.listen).toHaveBeenCalledWith("terminal-output", expect.any(Function));
    expect(handler).toHaveBeenCalledWith({ id: 3, data: "output" });
  });

  it("forwards window actions and does not swallow native failures", async () => {
    mocks.minimize.mockResolvedValue(undefined);
    mocks.toggleMaximize.mockResolvedValue(undefined);
    const failure = new Error("window unavailable");
    mocks.close.mockRejectedValue(failure);

    await expect(windowMinimize()).resolves.toBeUndefined();
    await expect(windowToggleMaximize()).resolves.toBeUndefined();
    await expect(windowClose()).rejects.toBe(failure);
  });
});

describe("isTaskEventPayload", () => {
  it("accepts the flat task-event contract", () => {
    expect(isTaskEventPayload({ event_type: "progress", id: "t-1", status: "running" })).toBe(true);
    expect(isTaskEventPayload({ event_type: "done", id: "t-1", status: "done", result: "ok" })).toBe(true);
  });

  it.each([
    ["null", null],
    ["non-object", "task-event"],
    ["missing id", { event_type: "progress", status: "running" }],
    ["missing status", { event_type: "progress", id: "t-1" }],
    ["empty id", { event_type: "progress", id: "", status: "running" }],
    ["non-string status", { event_type: "progress", id: "t-1", status: 1 }],
  ])("rejects %s", (_label, payload) => {
    expect(isTaskEventPayload(payload)).toBe(false);
  });
});

// 15.3b 契约守卫：subagent-event 负载是 JSON 对象（Rust emit json!），
// 历史上前端把它当 string 收——G3 契约错位。守卫拒绝非契约形态，
// 消费方不得用类型断言硬转（同 TasksPanel 的 isTaskEventPayload 范式）。
describe("isSubagentEventPayload", () => {
  it("接受五种合法事件形态", () => {
    const samples = [
      { event_type: "start", id: "sub-1", agent: "search", task: "t" },
      { event_type: "text", id: "sub-1", data: "delta" },
      { event_type: "done", id: "sub-1", result: "final" },
      { event_type: "error", id: "sub-1", data: "boom" },
      { event_type: "cancelled", id: "sub-1" },
    ];
    for (const sample of samples) {
      expect(isSubagentEventPayload(sample)).toBe(true);
    }
  });

  it("拒绝非对象与缺字段负载", () => {
    expect(isSubagentEventPayload("raw string")).toBe(false);
    expect(isSubagentEventPayload(null)).toBe(false);
    expect(isSubagentEventPayload({ event_type: "done" })).toBe(false);
    expect(isSubagentEventPayload({ id: "sub-1" })).toBe(false);
    expect(isSubagentEventPayload({ event_type: "unknown-kind", id: "sub-1" })).toBe(false);
  });
});
