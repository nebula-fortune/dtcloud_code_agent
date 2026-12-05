import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
  testDir: "./e2e",
  // 全局 expect 超时 5s→10s：quality:full 的 e2e 在满载机器上跑，编辑器
  // lazy chunk/首次首帧偶发超 5s（本轮实爆 desktop:9 与 webui:18 两例，
  // 隔离跑均 11s 通过）。放宽只延长失败判定上限，不改变通过语义。
  expect: { timeout: 10_000 },
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: process.env.CI ? 1 : undefined,
  reporter: [["list"], ["html", { open: "never" }]],
  use: {
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    video: "retain-on-failure",
  },
  webServer: [
    {
      command: "npm run dev --workspace desktop -- --host 127.0.0.1 --port 4190",
      url: "http://127.0.0.1:4190",
      reuseExistingServer: !process.env.CI,
      timeout: 120_000,
    },
    {
      command: "npm run dev --workspace webui -- --host 127.0.0.1 --port 4191",
      url: "http://127.0.0.1:4191",
      reuseExistingServer: !process.env.CI,
      timeout: 120_000,
    },
    {
      // automation/attach e2e：真实 daemon 进程（隔离 HOME + echo provider），
      // 包装器从 stdout 提取一次性 bootstrap token 落盘给 spec。/daemon/whoami
      // 无鉴权 200，作就绪探测。包装器用 `cargo run --bin dtcode` 启动：二进制
      // 一旦需要重编，编译就落在这个超时窗口里——只重编最后一个 crate 加链接
      // 就实测 8 分 16 秒（2026-12-04）；2026-12-05 quality:full 实爆：同一台
      // 机器上还有别的 cargo 构建在跑，20 分钟的窗口耗尽时二进制还没链接出来。
      // 所以编译不靠这个窗口兜：`npm run test:e2e` 先显式 `cargo build --bin
      // dtcode`（没有超时），走到这里时只剩启动，约 1 分钟。20 分钟是给慢盘上
      // 启动留的余量，只延长失败判定上限，不改变通过语义；直接
      // `npx playwright test` 没有这层保证。
      command: "node ./scripts/e2e-daemon.mjs",
      url: "http://127.0.0.1:4192/daemon/whoami",
      reuseExistingServer: !process.env.CI,
      timeout: 1_200_000,
    },
  ],
  projects: [
    {
      name: "daemon-chromium",
      testMatch: /automation-attach\.spec\.ts/,
      use: { ...devices["Desktop Chrome"], baseURL: "http://127.0.0.1:4192" },
    },
    {
      name: "desktop-chromium",
      testMatch: /desktop\.spec\.ts/,
      use: { ...devices["Desktop Chrome"], baseURL: "http://127.0.0.1:4190" },
    },
    {
      name: "webui-chromium",
      testMatch: /webui\.(spec|recovery)\.ts/,
      use: { ...devices["Desktop Chrome"], baseURL: "http://127.0.0.1:4191" },
    },
    {
      name: "webui-mobile",
      testMatch: /webui\.mobile\.spec\.ts/,
      use: {
        ...devices["Desktop Chrome"],
        baseURL: "http://127.0.0.1:4191",
        viewport: { width: 390, height: 844 },
        deviceScaleFactor: 1,
        hasTouch: true,
        isMobile: true,
      },
    },
    {
      name: "webui-tablet",
      testMatch: /webui\.mobile\.spec\.ts/,
      use: {
        ...devices["Desktop Chrome"],
        baseURL: "http://127.0.0.1:4191",
        viewport: { width: 768, height: 1024 },
        deviceScaleFactor: 1,
        hasTouch: true,
        isMobile: true,
      },
    },
    {
      name: "webui-landscape",
      testMatch: /webui\.mobile\.spec\.ts/,
      use: {
        ...devices["Desktop Chrome"],
        baseURL: "http://127.0.0.1:4191",
        viewport: { width: 844, height: 390 },
        deviceScaleFactor: 1,
        hasTouch: true,
        isMobile: true,
      },
    },
  ],
});
