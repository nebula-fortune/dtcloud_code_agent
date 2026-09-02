import { expect, test } from "@playwright/test";
import { installTauriMock, tauriCalls } from "./desktop.fixture";

test.beforeEach(async ({ page }) => {
  await installTauriMock(page);
  await page.goto("/");
});

test("opens a project, edits a file, saves it, and confirms deletion", async ({ page }) => {
  const initialMonacoRequests = await page.evaluate(() => performance.getEntriesByType("resource")
    .filter((entry) => entry.name.includes("monaco-editor")).length);
  expect(initialMonacoRequests).toBe(0);

  await page.getByRole("button", { name: /^打开项目$|^Open project$/ }).click();
  await expect(page.getByRole("treeitem", { name: /README\.md/ })).toBeVisible();

  await page.getByRole("treeitem", { name: /README\.md/ }).click();
  await expect(page.getByRole("tab", { name: /README\.md/ })).toBeVisible();
  await expect(page.locator(".monaco-editor")).toBeVisible();
  await expect.poll(async () => page.evaluate(() => performance.getEntriesByType("resource")
    .some((entry) => entry.name.includes("monaco-editor")))).toBe(true);
  await expect.poll(async () => page.evaluate(() => performance.getEntriesByType("resource")
    .some((entry) => entry.name.includes("markdown") && entry.name.includes("contribution")))).toBe(true);
  await page.locator(".monaco-editor").click();
  await page.keyboard.press("Control+End");
  await page.keyboard.type("\nE2E change");
  await page.keyboard.press("Control+s");
  await expect.poll(async () => (await tauriCalls(page)).some((call) => (
    call.cmd === "write_file" && String(call.args.content).includes("E2E change")
  ))).toBe(true);

  await page.getByRole("treeitem", { name: /README\.md/ }).click({ button: "right" });
  await page.getByRole("menuitem", { name: /^删除$|^Delete$/ }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("README.md");
  await dialog.getByRole("button", { name: /^确定$|^OK$/ }).click();
  await expect.poll(async () => (await tauriCalls(page)).some((call) => call.cmd === "delete_file")).toBe(true);
});

test("queues a second AI request and switches theme", async ({ page }) => {
  const input = page.getByRole("combobox");
  await input.fill("检查当前项目");
  await page.getByRole("button", { name: /^发送$|^Send$/ }).click();
  await expect(input).toHaveAttribute("placeholder", /回答生成中|Response in progress/);

  await input.fill("然后运行测试");
  await page.getByRole("button", { name: /^加入队列$|^Queue$/ }).click();
  await expect(page.getByText(/^已排队 1 条$|^1 messages queued$/)).toBeVisible();

  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await page.getByRole("button", { name: /^切换主题$|^Toggle theme$/ }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
});

test("keeps the editor usable in the minimum desktop window", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 700 });
  await expect(page.locator('[data-layout="compact"]')).not.toHaveCount(0);
  await expect(page.getByTestId("sidebar-panel")).toHaveCount(0);

  const chatBox = await page.getByTestId("chat-panel").boundingBox();
  expect(chatBox?.width).toBeLessThanOrEqual(340);

  await page.getByRole("button", { name: /^资源管理器$|^Explorer$/ }).click();
  await expect(page.getByTestId("sidebar-panel")).toBeVisible();
  await page.getByRole("button", { name: /^打开项目$|^Open project$/ }).click();
  await page.getByRole("treeitem", { name: /README\.md/ }).click();
  await expect(page.getByTestId("sidebar-panel")).toHaveCount(0);
  await expect(page.getByRole("tab", { name: /README\.md/ })).toBeVisible();
});

test("git panel shows branch/history and commits with a message", async ({ page }) => {
  await page.getByRole("button", { name: "源代码管理" }).click();
  const panel = page.getByTestId("sidebar-panel");
  await expect(panel).toBeVisible();
  await expect(panel).toContainText("分支");
  await expect(panel).toContainText("master");
  await expect(panel).toContainText("a1b2c3d");
  await expect(panel).toContainText("初始提交");

  const box = panel.getByPlaceholder("提交信息（Ctrl/Cmd+Enter 提交）");
  await box.fill("e2e: 测试提交");
  await panel.getByRole("button", { name: "提交", exact: true }).click();
  await expect.poll(async () => (await tauriCalls(page)).some((call) => (
    call.cmd === "git_commit" && String(call.args.message).includes("e2e: 测试提交")
  ))).toBe(true);
});
