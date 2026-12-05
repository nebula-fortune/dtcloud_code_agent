import type { Page, Route } from "@playwright/test";

const json = (route: Route, body: unknown) => route.fulfill({
  status: 200,
  contentType: "application/json",
  body: JSON.stringify(body),
});

export interface WebApiMock {
  /** 放行被 holdStreams 扣住的 chat/stream 请求。 */
  releaseStreams: () => void;
}

export async function installWebApiMock(
  page: Page,
  /**
   * holdStreams：把 chat/stream 扣住不回，直到 releaseStreams()。「生成中」的
   * 时长由测试决定而不是固定延时——依赖"第一轮还在生成"的断言才不会输给
   * 机器快慢。
   */
  { holdStreams = false }: { holdStreams?: boolean } = {},
): Promise<WebApiMock> {
  let release: () => void = () => {};
  const held = holdStreams
    ? new Promise<void>((resolve) => {
        release = resolve;
      })
    : null;
  await page.route("**/api/**", async (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path === "/api/session/new") return json(route, { session_id: "e2e-session" });
    if (path === "/api/mode") return json(route, { mode: "build" });
    if (path === "/api/chat/history") return json(route, { messages: [] });
    if (path === "/api/chat/stream") {
      if (held) await held;
      else await new Promise((resolve) => setTimeout(resolve, 1500));
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: "event: text\ndata: 已完成检查\n\nevent: done\ndata:\n\n",
      });
    }
    if (path === "/api/sessions") return json(route, { sessions: [] });
    if (path === "/api/project/files") return json(route, { files: [] });
    return json(route, {});
  });
  return { releaseStreams: release };
}
