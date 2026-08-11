import { expect, test } from "@playwright/test";
import { installTauriMock, tauriCalls } from "./desktop.fixture";

test.beforeEach(async ({ page }) => {
  await installTauriMock(page);
  await page.goto("/");
});

test("opens a project, edits a file, saves it, and confirms deletion", async ({ page }) => {
  await page.getByRole("button", { name: "打开项目", exact: true }).click();
  await expect(page.getByRole("treeitem", { name: /README\.md/ })).toBeVisible();

  await page.getByRole("treeitem", { name: /README\.md/ }).click();
  await expect(page.getByRole("tab", { name: /README\.md/ })).toBeVisible();
  await expect(page.locator(".monaco-editor")).toBeVisible();
  await page.locator(".monaco-editor").click();
  await page.keyboard.press("Control+End");
  await page.keyboard.type("\nE2E change");
  await page.keyboard.press("Control+s");
  await expect.poll(async () => (await tauriCalls(page)).some((call) => (
    call.cmd === "write_file" && String(call.args.content).includes("E2E change")
  ))).toBe(true);

  await page.getByRole("treeitem", { name: /README\.md/ }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "删除" }).click();
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toContainText("README.md");
  await dialog.getByRole("button", { name: "确定" }).click();
  await expect.poll(async () => (await tauriCalls(page)).some((call) => call.cmd === "delete_file")).toBe(true);
});

test("queues a second AI request and switches theme", async ({ page }) => {
  const input = page.getByRole("textbox");
  await input.fill("检查当前项目");
  await page.getByRole("button", { name: "发送消息" }).click();
  await expect(input).toHaveAttribute("placeholder", /回答生成中/);

  await input.fill("然后运行测试");
  await page.getByRole("button", { name: "加入消息队列" }).click();
  await expect(page.getByText("已排队 1 条", { exact: true })).toBeVisible();

  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await page.getByRole("button", { name: "切换主题" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
});
