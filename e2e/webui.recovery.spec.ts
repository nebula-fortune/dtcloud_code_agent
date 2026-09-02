import { expect, test, type Route } from "@playwright/test";
import { installWebApiMock } from "./webui.fixture";

const json = (route: Route, body: unknown) => route.fulfill({
  status: 200,
  contentType: "application/json",
  body: JSON.stringify(body),
});

test.beforeEach(async ({ page }) => {
  await installWebApiMock(page);
});

test("shows the pending-turn banner and injects the resume note on click", async ({ page }) => {
  let resumeCalls = 0;
  await page.route("**/api/chat/pending", (route) =>
    json(route, {
      session_id: "e2e-session",
      pending: { input: "修复登录 bug", started_at: "2026-09-02T10:00:00Z" },
    }));
  await page.route("**/api/chat/resume", (route) => {
    resumeCalls += 1;
    return json(route, { resumed: true });
  });
  await page.route("**/api/chat/history", (route) =>
    json(route, {
      session_id: "e2e-session",
      messages: [
        { seq: 1, role: "user", content: "[SYSTEM: 上一个 turn（开始于 2026-09-02T10:00:00Z，输入：修复登录 bug）未完成", branchable: true },
      ],
    }));

  await page.goto("/");
  const banner = page.getByTestId("pending-turn-banner");
  await expect(banner).toBeVisible();
  await expect(banner).toContainText("修复登录 bug");

  await banner.getByRole("button", { name: "恢复" }).click();
  await expect(banner).toBeHidden();
  expect(resumeCalls).toBe(1);
  // 恢复后历史刷新：注入的恢复提示消息进入消息流。
  await expect(page.getByText("[SYSTEM: 上一个 turn", { exact: false })).toBeVisible();
});

test("pending banner stays hidden when there is no unfinished turn", async ({ page }) => {
  await page.route("**/api/chat/pending", (route) =>
    json(route, { session_id: "e2e-session", pending: null }));
  await page.goto("/");
  await expect(page.getByTestId("pending-turn-banner")).toBeHidden();
});

test("runs /checkpoint list and /watch as local commands", async ({ page }) => {
  await page.route("**/api/checkpoint*", (route) => {
    if (route.request().method() === "GET") {
      return json(route, {
        checkpoints: [
          { id: "1756110000123", ts: "2026-09-02T10:00:00Z", cwd: "/repo", head: "abc1234", summary: "重构前" },
        ],
      });
    }
    return json(route, {});
  });
  await page.route("**/api/watch", (route) =>
    json(route, { active: true, command: "cargo test", replaced: false }));

  await page.goto("/");
  const input = page.getByRole("combobox");
  await expect(input).toBeEnabled();

  await input.fill("/checkpoint list");
  await input.press("Enter");
  await expect(page.getByText("1756110000123")).toBeVisible();
  await expect(page.getByText("重构前")).toBeVisible();

  await input.fill("/watch cargo test");
  await input.press("Enter");
  await expect(page.getByText("watch 已启动", { exact: false })).toBeVisible();

  await input.fill("/watch off");
  await input.press("Enter");
  await expect(page.getByText("已停止 watch。")).toBeVisible();
});

test("recovers when the SSE stream is interrupted mid-turn", async ({ page }) => {
  let streamCalls = 0;
  await page.route("**/api/chat/stream", async (route) => {
    streamCalls += 1;
    if (streamCalls === 1) {
      // 第一次：连接中断（服务进程被 kill 的等效模拟）。
      return route.abort("connectionreset");
    }
    return route.fulfill({
      status: 200,
      contentType: "text/event-stream",
      body: "event: text\ndata: 已完成检查\n\nevent: done\ndata:\n\n",
    });
  });

  await page.goto("/");
  const input = page.getByRole("combobox");
  await expect(input).toBeEnabled();

  await input.fill("检查代码");
  await input.press("Enter");
  // 中断后：错误以 assistant 消息呈现，输入恢复可用（会话状态不丢）。
  await expect(page.getByText("错误", { exact: false }).first()).toBeVisible();
  await expect(input).toBeEnabled();

  // 第二次请求走正常流：同一会话内可继续对话。
  await input.fill("再检查一次");
  await input.press("Enter");
  await expect(page.getByText("已完成检查").first()).toBeVisible();
});

test("shows the offline banner and recovers via retry", async ({ page }) => {
  let modeCalls = 0;
  await page.route("**/api/mode", async (route) => {
    modeCalls += 1;
    if (modeCalls === 1) return route.abort("failed");
    return json(route, { mode: "build" });
  });

  // 预置持久化会话 id：启动时走"探测已有会话"路径，mode 探测失败 → offline。
  await page.addInitScript(() => localStorage.setItem("dtcode_session_id", "e2e-session"));
  await page.goto("/");
  const banner = page.locator(".connection-banner");
  await expect(banner).toBeVisible();
  await expect(banner).toContainText("本地服务暂不可用");

  await banner.getByRole("button", { name: "立即重试" }).click();
  await expect(banner).toBeHidden();
});
