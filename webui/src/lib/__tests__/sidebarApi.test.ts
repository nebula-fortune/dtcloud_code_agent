import { afterEach, describe, expect, it, vi } from "vitest";
import {
  fetchPlugins,
  fetchProjectFiles,
  fetchSkills,
  fetchTools,
  searchProjectFiles,
} from "../sidebarApi";

afterEach(() => vi.restoreAllMocks());

function respond(body: unknown, ok = true) {
  vi.spyOn(globalThis, "fetch").mockResolvedValue({
    ok,
    status: ok ? 200 : 503,
    json: async () => body,
  } as Response);
}

describe("sidebarApi", () => {
  it("encodes nested project paths", async () => {
    respond({ files: [{ name: "app.ts", path: "src/app.ts", is_dir: false }] });
    await expect(fetchProjectFiles("src components")).resolves.toHaveLength(1);
    expect(fetch).toHaveBeenCalledWith("/api/files?path=src%20components", {
      credentials: "include",
      signal: undefined,
    });
  });

  const collectionRequests: Array<[string, () => Promise<unknown[]>]> = [
    ["skills", fetchSkills],
    ["plugins", fetchPlugins],
    ["tools", fetchTools],
  ];

  it.each(collectionRequests)("normalizes missing %s collections", async (_name, request) => {
    respond({});
    await expect(request()).resolves.toEqual([]);
  });

  it("passes search cancellation through to fetch", async () => {
    respond({ results: ["src/App.tsx"] });
    const controller = new AbortController();
    await expect(searchProjectFiles("App", controller.signal)).resolves.toEqual(["src/App.tsx"]);
    expect(fetch).toHaveBeenCalledWith("/api/search?q=App", {
      credentials: "include",
      signal: controller.signal,
    });
  });

  it("rejects failed responses consistently", async () => {
    respond({}, false);
    await expect(fetchTools()).rejects.toThrow("/api/tools: HTTP 503");
  });
});
