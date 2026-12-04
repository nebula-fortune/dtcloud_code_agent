import { expect, test, type Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { installWebApiMock } from "./webui.fixture";

async function expectNoA11yViolations(page: Page, context: string) {
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
    .analyze();
  expect(results.violations, `${context} violations`).toEqual([]);
}

test.beforeEach(async ({ page }) => {
  await installWebApiMock(page);
  await page.goto("/");
  await expect(page.getByPlaceholder("输入消息... (Shift+Enter 换行，输入 / 查看命令)")).toBeEnabled();
});

test("supports command navigation, queued requests, and persistent themes", async ({ page }) => {
  // 队列断言要求第二条消息入队时第一轮仍在生成。默认 mock 的固定 1.5s 延时在
  // 满载机器上会被两次回车之间的耗时吃掉，第二条消息就变成独立一轮、不进队列
  // （2026-12-04 quality:full 实爆）。这里扣住 stream 到断言完毕再放行；后注册
  // 的 route 先匹配，覆盖 beforeEach 装的默认 mock。
  const { releaseStreams } = await installWebApiMock(page, { holdStreams: true });

  await page.keyboard.press("Control+k");
  const palette = page.getByRole("dialog", { name: "命令面板" });
  await expect(palette).toBeVisible();
  await palette.getByLabel("关闭命令面板").click();

  const input = page.getByRole("combobox");
  await input.fill("分析项目结构");
  await input.press("Enter");
  await expect(input).toHaveAttribute("placeholder", "回答生成中，Enter 将消息加入队列");

  await input.fill("补充测试建议");
  await input.press("Enter");
  await expect(page.getByText("已排队 1 条", { exact: false })).toBeVisible();
  releaseStreams();

  // 主题切换是 mod+alt+t：裸 Ctrl+T 是浏览器保留键，页面拦不到（批次7 改）。
  await page.keyboard.press("Control+Alt+t");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
});

test("switches and persists the interface language", async ({ page }) => {
  await page.getByRole("button", { name: "设置" }).click();
  await page.getByRole("button", { name: "English" }).click();

  await expect(page.locator("html")).toHaveAttribute("lang", "en-US");
  await expect(page.locator(".workspace-brand")).toContainText("DTCode");
  await expect(page.locator(".workspace-product")).toHaveText("Coding Agent");
  await expect(page.getByRole("heading", { name: "Settings" })).toBeVisible();

  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("lang", "en-US");
  await expect(page.locator(".workspace-brand")).toContainText("DTCode");
  await expect(page.locator(".workspace-product")).toHaveText("Coding Agent");
  await expect(page.getByPlaceholder("Type a message... (Shift+Enter for newline, type / for commands)")).toBeEnabled();
  await page.getByRole("button", { name: "Sessions" }).click();
  await expect(page.getByText("Sessions (0)")).toBeVisible();
  await expect(page.getByText("No active sessions")).toBeVisible();
});

test("has no detectable WCAG A or AA violations", async ({ page }) => {
  for (const theme of ["dark", "light"] as const) {
    if (theme === "light") {
      // 主题切换是 mod+alt+t：裸 Ctrl+T 是浏览器保留键（批次7 改）。
      await page.keyboard.press("Control+Alt+t");
      await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
      // 主题切换带 transition-colors：不等过渡结束，axe 会在动画中途
      // 采样到过渡色（对比度误报，慢机器上偶发）。等一拍让颜色落定。
      await page.waitForTimeout(400);
    }
    await expectNoA11yViolations(page, `${theme} theme`);
  }
});

test("keeps command and settings surfaces accessible", async ({ page }) => {
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("dialog", { name: "命令面板" })).toBeVisible();
  await expectNoA11yViolations(page, "command palette");
  await page.getByLabel("关闭命令面板").click();

  await page.getByRole("button", { name: "设置" }).click();
  await expect(page.getByRole("heading", { name: "设置" })).toBeVisible();
  // 侧栏开合带 transition-colors,axe 在动画中途会采样到过渡色(对比度
  // 误报,慢机器上必现——2026-10-05 全量门禁 3 连挂,落定后探针实测
  // 0 违规)。与上方主题切换的 400ms 同款处理,取更宽裕的一拍。
  await page.waitForTimeout(600);
  await expectNoA11yViolations(page, "settings sidebar");
});

test("keeps long conversation history accessible", async ({ page }) => {
  const messages = Array.from({ length: 65 }, (_, index) => ({
    seq: index + 1,
    role: index % 2 === 0 ? "user" : "assistant",
    content: `history message ${index + 1}`,
    branchable: true,
  }));
  await page.route("**/api/chat/history", (route) => route.fulfill({
    status: 200,
    contentType: "application/json",
    body: JSON.stringify({ messages }),
  }));
  await page.reload();

  await expect(page.getByText("history message 65")).toBeVisible();
  await expect(page.getByRole("button", { name: "显示更早的 5 条消息" })).toBeVisible();
  await expect(page.locator(".msg-bubble")).toHaveCount(60);
  await page.getByRole("button", { name: "显示更早的 5 条消息" }).click();
  await expect(page.getByText("history message 1", { exact: true })).toBeVisible();
  await expect(page.getByText("history message 65", { exact: true })).toHaveCount(0);
  await expect(page.locator(".msg-bubble")).toHaveCount(60);
  await expect(page.getByRole("button", { name: "显示较新的 5 条消息" })).toBeVisible();
  await expectNoA11yViolations(page, "windowed conversation");
});

test("announces service failures accessibly", async ({ page }) => {
  await page.unroute("**/api/**");
  await page.route("**/api/**", (route) => route.fulfill({
    status: 503,
    contentType: "application/json",
    body: JSON.stringify({ error: "service unavailable" }),
  }));
  await page.reload();

  await expect(page.locator(".connection-banner")).toBeVisible();
  await expectNoA11yViolations(page, "offline state");
});

test("records app readiness and first-token performance", async ({ page }) => {
  const input = page.getByRole("combobox");
  await input.fill("测量响应性能");
  await input.press("Enter");
  await expect(page.getByText("已完成检查")).toBeVisible();

  const readMetrics = () => page.evaluate(() => (
    (globalThis as typeof globalThis & {
      __DTCODE_PERFORMANCE_METRICS__?: Array<{ name: string; value: number }>;
    }).__DTCODE_PERFORMANCE_METRICS__ ?? []
  ));
  // 事件驱动地等待两个指标落盘，而不是假设它们在某固定延迟后已存在
  await expect
    .poll(async () => (await readMetrics()).map((metric) => metric.name), { timeout: 15_000 })
    .toEqual(expect.arrayContaining(["app.ready_ms", "chat.first_token_ms"]));

  const metrics = await readMetrics();
  const ready = metrics.find((metric) => metric.name === "app.ready_ms");
  const firstToken = metrics.find((metric) => metric.name === "chat.first_token_ms");
  // 只保留宽松的上限作为回归护栏：mock 固定延迟是 1500ms，慢 CI 机器上
  // 调度抖动会轻松把 ready/firstToken 推高，不与 mock 的具体延迟值耦合。
  expect(ready?.value, "app.ready_ms").toBeLessThan(10_000);
  expect(firstToken?.value, "chat.first_token_ms").toBeLessThan(15_000);
});

test("matches the dark and light workspace baselines", async ({ page }) => {
  await expect(page).toHaveScreenshot("webui-workspace-dark.png", {
    animations: "disabled",
    caret: "hide",
    maxDiffPixelRatio: 0.01,
  });

  // 主题切换是 mod+alt+t：裸 Ctrl+T 是浏览器保留键（批次7 改）。
  await page.keyboard.press("Control+Alt+t");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await expect(page).toHaveScreenshot("webui-workspace-light.png", {
    animations: "disabled",
    caret: "hide",
    maxDiffPixelRatio: 0.01,
  });
});
