import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { installWebApiMock } from "./webui.fixture";

test.beforeEach(async ({ page }) => {
  await installWebApiMock(page);
  await page.goto("/");
  await expect(page.getByPlaceholder("输入需求，Enter 发送")).toBeEnabled();
});

test("keeps primary navigation and settings usable on touch layouts", async ({ page }, testInfo) => {
  test.skip(testInfo.project.name === "webui-landscape", "Landscape uses the desktop navigation breakpoint");

  const navigation = page.getByRole("navigation", { name: "主要导航" });
  await expect(navigation).toBeVisible();
  await navigation.getByRole("button", { name: "更多" }).click();

  const more = page.getByRole("dialog", { name: "更多功能" });
  await expect(more).toBeVisible();
  await more.getByRole("button", { name: "设置" }).click();

  const sidebar = page.getByRole("complementary", { name: "侧边栏" });
  await expect(sidebar).toBeVisible();
  await expect(sidebar.getByRole("heading", { name: "设置" })).toBeVisible();
  await sidebar.getByRole("button", { name: "关闭侧边栏" }).click();

  await expect(page.getByPlaceholder("输入需求，Enter 发送")).toBeVisible();
  await expect(navigation).toBeVisible();
});

test("matches the compact workspace visual baseline", async ({ page }) => {
  await expect(page).toHaveScreenshot("webui-compact-workspace.png", {
    animations: "disabled",
    caret: "hide",
    maxDiffPixelRatio: 0.01,
  });
});

test(
  "keeps touch navigation and settings free of detectable accessibility violations",
  async ({ page }, testInfo) => {
    test.skip(testInfo.project.name === "webui-landscape", "Landscape uses the desktop navigation breakpoint");

    const navigation = page.getByRole("navigation", { name: "主要导航" });
    await navigation.getByRole("button", { name: "更多" }).click();
    let results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations).toEqual([]);

    await page.getByRole("dialog", { name: "更多功能" }).getByRole("button", { name: "设置" }).click();
    results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations).toEqual([]);
  },
);
