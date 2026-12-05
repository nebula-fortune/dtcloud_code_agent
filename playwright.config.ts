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
      // 无鉴权 200，作就绪探测。启动要先 `cargo run --bin dtcode`：cli 一旦
      // 需要重编（改了它依赖的 crate，或 webui/dist 变了——SPA 是编译期嵌入
      // 的），只重编最后一个 crate 加链接就实测 8 分 16 秒（2026-12-04，本机
      // I/O 吃紧，174 MiB 调试二进制），原先 6 分钟的上限两次让 quality:full
      // 假红。放宽到 20 分钟只延长失败判定上限，不改变通过语义；二进制已是
      // 最新时启动约 1 分钟。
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
