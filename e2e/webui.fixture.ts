import type { Page, Route } from "@playwright/test";

const json = (route: Route, body: unknown) => route.fulfill({
  status: 200,
  contentType: "application/json",
  body: JSON.stringify(body),
});

export async function installWebApiMock(page: Page) {
  await page.route("**/api/**", async (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path === "/api/session/new") return json(route, { session_id: "e2e-session" });
    if (path === "/api/mode") return json(route, { mode: "build" });
    if (path === "/api/chat/history") return json(route, { messages: [] });
    if (path === "/api/chat/stream") {
      await new Promise((resolve) => setTimeout(resolve, 1500));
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
}
