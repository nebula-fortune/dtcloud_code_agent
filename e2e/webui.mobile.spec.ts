import { expect, test } from "@playwright/test";
import type { Page, TestInfo } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { installWebApiMock } from "./webui.fixture";

test.beforeEach(async ({ page }) => {
  await installWebApiMock(page);
  await page.goto("/");
  await expect(page.getByPlaceholder("输入消息... (Shift+Enter 换行，输入 / 查看命令)")).toBeEnabled();
});

function responsiveNavigation(page: Page, testInfo: TestInfo) {
  return testInfo.project.name === "webui-landscape"
    ? page.getByRole("navigation", { name: "功能导航" })
    : page.getByRole("navigation", { name: "主要导航" });
}

async function openResponsiveSettings(page: Page, testInfo: TestInfo) {
  const navigation = responsiveNavigation(page, testInfo);
  await expect(navigation).toBeVisible();
  if (testInfo.project.name === "webui-landscape") {
    await navigation.getByRole("button", { name: "设置" }).click();
  } else {
    await navigation.getByRole("button", { name: "更多" }).click();
    const more = page.getByRole("dialog", { name: "更多功能" });
    await expect(more).toBeVisible();
    await more.getByRole("button", { name: "设置" }).click();
  }
  return navigation;
}

test("keeps responsive navigation and settings usable on touch layouts", async ({ page }, testInfo) => {
  const navigation = await openResponsiveSettings(page, testInfo);

  // 设置已改为居中模态（侧栏窄空间放不下设置表单），验证模态打开与关闭
  const dialog = page.getByRole("dialog", { name: "设置" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("heading", { name: "设置" })).toBeVisible();
  await dialog.getByRole("button", { name: "关闭" }).click();
  await expect(dialog).toBeHidden();

  await expect(page.getByPlaceholder("输入消息... (Shift+Enter 换行，输入 / 查看命令)")).toBeVisible();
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
    // 模态/浮层有 200ms 进场 transition，axe 在动画途中会把半透明前景算成对比度
    // 违规；reduced-motion 下 OverlayFrame/Popover 直接落到终止态，扫描结果确定。
    await page.emulateMedia({ reducedMotion: "reduce" });
    if (testInfo.project.name !== "webui-landscape") {
      const navigation = responsiveNavigation(page, testInfo);
      await navigation.getByRole("button", { name: "更多" }).click();
      const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
      expect(results.violations).toEqual([]);
      await page.getByRole("dialog", { name: "更多功能" }).getByRole("button", { name: "设置" }).click();
    } else {
      await openResponsiveSettings(page, testInfo);
    }

    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations).toEqual([]);
  },
);
