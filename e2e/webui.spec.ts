import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { installWebApiMock } from "./webui.fixture";

test.beforeEach(async ({ page }) => {
  await installWebApiMock(page);
  await page.goto("/");
  await expect(page.getByPlaceholder("输入需求，Enter 发送")).toBeEnabled();
});

test("supports command navigation, queued requests, and persistent themes", async ({ page }) => {
  await page.keyboard.press("Control+k");
  const palette = page.getByRole("dialog", { name: "命令面板" });
  await expect(palette).toBeVisible();
  await palette.getByLabel("关闭命令面板").click();

  const input = page.getByRole("textbox");
  await input.fill("分析项目结构");
  await input.press("Enter");
  await expect(input).toHaveAttribute("placeholder", "回答生成中，Enter 将消息加入队列");

  await input.fill("补充测试建议");
  await input.press("Enter");
  await expect(page.getByText("已排队 1 条", { exact: false })).toBeVisible();

  await page.keyboard.press("Control+t");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
});

test("switches and persists the interface language", async ({ page }) => {
  await page.getByRole("button", { name: "设置" }).click();
  await page.getByRole("button", { name: "English" }).click();

  await expect(page.locator("html")).toHaveAttribute("lang", "en-US");
  await expect(page.getByText("DTCloud Coding Agent")).toBeVisible();
  await expect(page.getByRole("heading", { name: "Settings" })).toBeVisible();

  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("lang", "en-US");
  await expect(page.getByText("DTCloud Coding Agent")).toBeVisible();
  await expect(page.getByPlaceholder("Describe what you need; press Enter to send")).toBeEnabled();
  await page.getByRole("button", { name: "Sessions" }).click();
  await expect(page.getByText("Sessions (0)")).toBeVisible();
  await expect(page.getByText("No active sessions")).toBeVisible();
});

test("has no detectable WCAG A or AA violations", async ({ page }) => {
  for (const theme of ["dark", "light"] as const) {
    if (theme === "light") {
      await page.keyboard.press("Control+t");
      await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    }
    const results = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    expect(results.violations, `${theme} theme violations`).toEqual([]);
  }
});

test("matches the dark and light workspace baselines", async ({ page }) => {
  await expect(page).toHaveScreenshot("webui-workspace-dark.png", {
    animations: "disabled",
    caret: "hide",
    maxDiffPixelRatio: 0.01,
  });

  await page.keyboard.press("Control+t");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await expect(page).toHaveScreenshot("webui-workspace-light.png", {
    animations: "disabled",
    caret: "hide",
    maxDiffPixelRatio: 0.01,
  });
});
