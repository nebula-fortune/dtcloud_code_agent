import { expect, test } from "@playwright/test";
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
