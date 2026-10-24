import { afterEach, describe, expect, it, vi } from "vitest";
import { httpAutomationsTransport, httpMemoriesTransport, httpRulesTransport } from "../panelApi";

function jsonResponse(body: unknown, init?: { ok?: boolean; status?: number }): Response {
  return {
    ok: init?.ok ?? true,
    status: init?.status ?? 200,
    json: () => Promise.resolve(body),
  } as unknown as Response;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("httpRulesTransport", () => {
  it("list() maps GET /api/rules and tolerates a missing rules field", async () => {
    const fetchMock = vi.fn().mockResolvedValue(jsonResponse({ rules: [{ name: "a", path: "/p/a", source: "project", content: "x" }] }));
    vi.stubGlobal("fetch", fetchMock);
    await expect(httpRulesTransport.list()).resolves.toHaveLength(1);
    expect(fetchMock).toHaveBeenCalledWith("/api/rules", expect.objectContaining({ credentials: "include" }));

    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(jsonResponse({})));
    await expect(httpRulesTransport.list()).resolves.toEqual([]);
  });

  it("create/save/delete post the expected JSON bodies", async () => {
    const fetchMock = vi.fn().mockResolvedValue(jsonResponse({}));
    vi.stubGlobal("fetch", fetchMock);

    await httpRulesTransport.create("guide", "content");
    await httpRulesTransport.save("/p/guide.md", "next");
    await httpRulesTransport.delete("/p/guide.md");

    const calls = fetchMock.mock.calls.map(([url, init]) => [url, JSON.parse((init as RequestInit).body as string)]);
    expect(calls).toEqual([
      ["/api/rules", { name: "guide", content: "content" }],
      ["/api/rules/save", { path: "/p/guide.md", content: "next" }],
      ["/api/rules/delete", { path: "/p/guide.md" }],
    ]);
    for (const [, init] of fetchMock.mock.calls) {
      expect((init as RequestInit).method).toBe("POST");
      expect((init as RequestInit).headers).toEqual({ "content-type": "application/json" });
    }
  });

  it("surfaces the server error body (e.g. 409 on duplicate create)", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(jsonResponse({ error: "规则已存在" }, { ok: false, status: 409 })));
    await expect(httpRulesTransport.create("guide", "")).rejects.toThrow("规则已存在");
  });
});

describe("httpMemoriesTransport", () => {
  it("list() maps GET /api/memories and tolerates a missing memories field", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(jsonResponse({ memories: [{ key: "k", value: "v" }] })));
    await expect(httpMemoriesTransport.list()).resolves.toEqual([{ key: "k", value: "v" }]);

    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(jsonResponse({})));
    await expect(httpMemoriesTransport.list()).resolves.toEqual([]);
  });

  it("set/delete post the expected JSON bodies", async () => {
    const fetchMock = vi.fn().mockResolvedValue(jsonResponse({}));
    vi.stubGlobal("fetch", fetchMock);

    await httpMemoriesTransport.set("k", "v");
    await httpMemoriesTransport.delete("k");

    const calls = fetchMock.mock.calls.map(([url, init]) => [url, JSON.parse((init as RequestInit).body as string)]);
    expect(calls).toEqual([
      ["/api/memories", { key: "k", value: "v" }],
      ["/api/memories/delete", { key: "k" }],
    ]);
  });

  it("falls back to an HTTP status message when the error body is not JSON", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({
      ok: false,
      status: 500,
      json: () => Promise.reject(new Error("not json")),
    } as unknown as Response));
    await expect(httpMemoriesTransport.list()).rejects.toThrow("HTTP 500");
  });
});

describe("httpAutomationsTransport", () => {
  const AUTOMATION = {
    id: "auto-1",
    name: "晨报",
    cron: "0 9 * * *",
    prompt: "汇总",
    session_policy: "shared",
    mode_preset: "plan",
    enabled: true,
    created_at: "2026-10-24T00:00:00+00:00",
    last_fired_at: null,
    next_run_at: "2026-10-25T01:00:00+00:00",
    missed_policy: "run_once",
  };

  it("list() maps GET /daemon/automation and tolerates a missing automations field", async () => {
    const fetchMock = vi.fn().mockResolvedValue(jsonResponse({ automations: [AUTOMATION] }));
    vi.stubGlobal("fetch", fetchMock);
    await expect(httpAutomationsTransport.list()).resolves.toHaveLength(1);
    expect(fetchMock).toHaveBeenCalledWith("/daemon/automation", expect.objectContaining({ credentials: "include" }));

    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(jsonResponse({})));
    await expect(httpAutomationsTransport.list()).resolves.toEqual([]);
  });

  it("patch() issues PATCH to /daemon/automation/:id; remove() issues DELETE", async () => {
    const fetchMock = vi.fn().mockResolvedValue(jsonResponse({ automation: { ...AUTOMATION, enabled: false } }));
    vi.stubGlobal("fetch", fetchMock);

    await httpAutomationsTransport.patch("auto-1", { enabled: false });
    await httpAutomationsTransport.remove("auto-1");
    await httpAutomationsTransport.runs("auto-1", 20);

    const calls = fetchMock.mock.calls as Array<[string, RequestInit]>;
    expect(calls[0][0]).toBe("/daemon/automation/auto-1");
    expect(calls[0][1].method).toBe("PATCH");
    expect(JSON.parse(calls[0][1].body as string)).toEqual({ enabled: false });
    expect(calls[1][0]).toBe("/daemon/automation/auto-1");
    expect(calls[1][1].method).toBe("DELETE");
    expect(calls[2][0]).toBe("/daemon/automation/auto-1/runs?limit=20");
  });

  it("create() unwraps the automation envelope", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(jsonResponse({ automation: AUTOMATION })));
    await expect(
      httpAutomationsTransport.create({ name: "晨报", cron: "0 9 * * *", prompt: "汇总" }),
    ).resolves.toMatchObject({ id: "auto-1", mode_preset: "plan" });
  });
});
