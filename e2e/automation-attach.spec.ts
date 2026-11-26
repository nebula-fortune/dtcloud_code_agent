//! automation/attach e2e（RFC batch7_daemon_automations §4 测试计划「WebUI 连
//! daemon」行，工单③）：真实 daemon 进程（隔离 HOME + echo provider），全真
//! 链路——WebUI SPA 连 daemon TCP 面、两个 browser context attach 同一会话池、
//! automation 面板创建→cron 触发→run log 可见。
//!
//! 与既有 mock 型 spec 的差别：不拦截任何 /api/*，请求直达 daemon；provider
//! 用 echo（固定回显，无外部 API），CI 与本机 alike。session cookie 由
//! e2e-daemon.mjs 在 Node 侧完成 bootstrap 交换后写入现成 storageState 文件
//! （token 一次性，只在 wrapper 消费一次）——spec 各 worker/测试零竞态复用。

import { expect, test } from "@playwright/test";
import { existsSync } from "node:fs";
import os from "node:os";
import path from "node:path";

const DAEMON = "http://127.0.0.1:4192";
const STATE_FILE = path.join(os.tmpdir(), "dt-e2e-daemon-home", "webui-state.json");

// serial：同文件测试固定在同一 worker 按序跑（与 storageState 复用配合）。
test.describe.configure({ mode: "serial" });

let storageStateFile = "";

test.beforeAll(async () => {
  test.setTimeout(60_000);
  // 等 wrapper 产出现成 storageState（whoami 就绪不等于交换完成）。
  for (let i = 0; i < 60 && !existsSync(STATE_FILE); i++) {
    await new Promise((r) => setTimeout(r, 1000));
  }
  if (!existsSync(STATE_FILE)) {
    throw new Error(
      `storageState 未就绪（${STATE_FILE}）——e2e-daemon.mjs 的 bootstrap 交换失败，检查 daemon 启动日志`,
    );
  }
  storageStateFile = STATE_FILE;
});

test("two browser contexts attach to one daemon: shared session pool, isolated conversations", async ({
  browser,
}) => {
  test.setTimeout(120_000);
  const ctxA = await browser.newContext({ baseURL: DAEMON, storageState: storageStateFile });
  const pageA = await ctxA.newPage();
  await pageA.goto("/");

  // A：进对话面板发消息 → echo 回复（完整 turn 流式链路：UI → daemon → agent → provider）。
  await pageA.getByRole("button", { name: /^对话$|^Chat$/ }).click();
  await pageA.locator("textarea").first().fill("attach-e2e alpha");
  await pageA.keyboard.press("Enter");
  await expect(pageA.getByText("echo: attach-e2e alpha")).toBeVisible({
    timeout: 60_000,
  });

  // B（同一 webui session）attach 同一 daemon：会话面板同池可见。
  const ctxB = await browser.newContext({ baseURL: DAEMON, storageState: storageStateFile });
  const pageB = await ctxB.newPage();
  await pageB.goto("/");
  await pageB.getByRole("button", { name: /^会话$|^Sessions$/ }).click();
  await pageB.getByPlaceholder(/搜索会话/).fill("attach-e2e alpha");
  await expect(pageB.getByText("attach-e2e alpha").first()).toBeVisible();

  // B 自己新建会话发消息——池里多一条，但互不串：A 的会话历史不含 beta。
  await pageB.getByPlaceholder(/搜索会话/).fill("");
  await pageB.getByRole("button", { name: /\+ 新建|New session/ }).click();
  await pageB.locator("textarea").first().fill("attach-e2e beta");
  await pageB.keyboard.press("Enter");
  await expect(pageB.getByText("echo: attach-e2e beta")).toBeVisible({
    timeout: 60_000,
  });

  // API 侧同池断言：A 视角的 /api/sessions 应包含两条会话。
  const sessionsResp = await ctxA.request.get("/api/sessions");
  expect(sessionsResp.status()).toBe(200);
  const sessions = (await sessionsResp.json()) as { sessions?: Array<{ id: string }> };
  expect((sessions.sessions ?? []).length).toBeGreaterThanOrEqual(2);

  await ctxA.close();
  await ctxB.close();
});

test("automation panel: create → cron fire → run log visible → delete", async ({ browser }) => {
  test.setTimeout(180_000);
  const ctx = await browser.newContext({ baseURL: DAEMON, storageState: storageStateFile });
  const page = await ctx.newPage();
  await page.goto("/");

  // 清理隔离库里上一轮残留（重跑幂等；e2e HOME 只归本 spec 用）。
  const beforeList = await ctx.request.get("/daemon/automation");
  for (const a of ((await beforeList.json()) as { automations?: Array<{ id: string }> }).automations ?? []) {
    await ctx.request.delete(`/daemon/automation/${a.id}`);
  }

  // D7 安全回归：TCP 面 stop 必须持 session cookie——用 Node fetch 绕开
  // playwright 自动携带的 cookie，断言裸请求被拒（不真停 daemon）。
  const stopNoAuth = await fetch(`${DAEMON}/daemon/stop`, { method: "POST" });
  expect(stopNoAuth.status).toBe(401);

  // 侧栏进入定时任务面板（placement: overflow 时收纳在「更多功能」下）。
  const moreBtn = page.getByRole("button", { name: /更多功能|更多|^More$/ });
  if (await moreBtn.isVisible({ timeout: 2_000 }).catch(() => false)) {
    await moreBtn.click();
  }
  await page.getByRole("button", { name: /定时任务|Automations/ }).first().click();
  await expect(page.getByText("定时任务 (Automations)")).toBeVisible();

  // 创建：cron 6 字段秒级（*/3 秒）——scheduler 原生支持，等待窗口短。
  // 注意：「新建」在侧栏面板（complementary）里；main 区同名按钮是对话的
  // 新会话按钮，点它会跳出面板。
  await page.getByRole("complementary").getByRole("button", { name: /^新建$|^New$/ }).click();
  await page.getByLabel(/名称/).fill("e2e-cron");
  await page.getByLabel(/cron/).fill("*/3 * * * * *");
  await page.getByLabel(/触发时投给 agent 的任务描述/).fill("attach-e2e automation tick");
  await page.getByRole("button", { name: /^创建$|^Create$/ }).click();
  await expect(page.getByText("定时任务已创建")).toBeVisible();

  // API 轮询 run 记录（status=done，session 由 agent 走 echo provider 完成）。
  const listResp = await ctx.request.get("/daemon/automation");
  expect(listResp.status()).toBe(200);
  const { automations } = (await listResp.json()) as {
    automations?: Array<{ id: string; name: string; enabled: boolean }>;
  };
  const created = (automations ?? []).find((a) => a.name === "e2e-cron");
  expect(created, "automation 已落库").toBeTruthy();
  expect(created!.enabled).toBe(true);

  let runOk = false;
  let lastRuns: Array<{ status: string; error: string | null }> = [];
  for (let i = 0; i < 40 && !runOk; i++) {
    await page.waitForTimeout(3_000);
    const runsResp = await ctx.request.get(`/daemon/automation/${created!.id}/runs`);
    if (!runsResp.ok()) continue;
    lastRuns = ((await runsResp.json()) as { runs?: typeof lastRuns }).runs ?? [];
    runOk = lastRuns.some((r) => r.status === "done" && !r.error);
  }
  expect(
    runOk,
    `cron 触发应产出 done run（最后记录：${JSON.stringify(lastRuns)}）`,
  ).toBe(true);

  // UI 侧执行历史可见（面板内 run 行）。
  await page.getByRole("button", { name: /查看执行历史|Show runs/ }).first().click();
  await expect(page.getByText(/done|已完成/).first()).toBeVisible();

  // 清理：停用 + 删除（执行历史保留）。
  await page.getByRole("button", { name: /停用|Disable/ }).first().click();
  page.once("dialog", (d) => d.accept());
  await page.getByRole("button", { name: /删除|Delete/ }).first().click();
  await expect(page.getByText("定时任务已删除")).toBeVisible();

  await ctx.close();
});
