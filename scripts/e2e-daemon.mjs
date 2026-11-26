#!/usr/bin/env node
// Playwright webServer 包装器：automation/attach e2e 需要一个**真实的
// daemon 进程**（RFC batch7 测试计划「WebUI 连 daemon」行）。职责：
//
// 1. 建隔离 HOME（os.tmpdir/dt-e2e-daemon-home）并写入 echo provider
//    配置——daemon 的配置/凭据/automations.db 全部落在这里，绝不碰
//    真实用户配置（AGENTS.md：测试不得读写真实用户数据库或配置）；
// 2. 确保 webui/dist 存在（rust-embed 在 cargo 编译期嵌入 SPA，缺失则
//    先构建 webui workspace）；
// 3. spawn `cargo run --bin dtcode -- daemon start --http ...`，从 stdout
//    提取一次性 bootstrap token 落盘（spec 用它换取 session cookie）；
// 4. 信号转发与退出清理（Windows 下 taskkill /T 连孙进程一起收）。
import { spawn, spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const PORT = 4192;
const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const HOME = path.join(os.tmpdir(), "dt-e2e-daemon-home");
const TOKEN_FILE = path.join(HOME, "bootstrap-token.txt");
const STATE_FILE = path.join(HOME, "webui-state.json");

// 0) 清场：daemon 的 IPC socket 按用户全局唯一——残留实例会让新 daemon
// already_running 短路（不打印 bootstrap token，spec 拿到的是陈旧已消费
// 的 token）。显式 stop 后再删旧 token 文件，保证 TOKEN_FILE 与本 wrapper
// 起的 daemon 一一对应。
spawnSync("cargo", ["run", "--bin", "dtcode", "--", "daemon", "stop"], {
  cwd: ROOT,
  stdio: "ignore",
  shell: process.platform === "win32",
});
rmSync(TOKEN_FILE, { force: true });
// session 存于 daemon 进程内存——daemon 重启后旧 storageState cookie 全部失效，
// 必须与 token 一起清理，spec 的 existsSync 复用逻辑才不会拿到死 cookie。
rmSync(STATE_FILE, { force: true });
rmSync(path.join(HOME, "webui-state.lock"), { recursive: true, force: true });

// 1) 隔离 HOME + echo provider 配置（echo：固定回显、无外部调用）。
mkdirSync(path.join(HOME, ".dtcloud-code"), { recursive: true });
writeFileSync(
  path.join(HOME, ".dtcloud-code", "config.toml"),
  [
    "[[providers]]",
    'name = "echo"',
    'kind = "echo"',
    'base_url = "http://127.0.0.1:1"',
    'model = "echo-model"',
    "",
  ].join("\n"),
);

// 2) rust-embed 编译期需要 webui/dist。
if (!existsSync(path.join(ROOT, "webui", "dist", "index.html"))) {
  const build = spawnSync("npm", ["run", "build", "--workspace", "webui"], {
    cwd: ROOT,
    stdio: "inherit",
    shell: process.platform === "win32",
  });
  if (build.status !== 0) {
    console.error("[e2e-daemon] webui build failed");
    process.exit(build.status ?? 1);
  }
}

// 3) spawn daemon（隔离 HOME 由 env 注入，home_dir() 读 HOME/USERPROFILE）。
//    注意：HOME 不能裸改——rustup/cargo 的工具链与注册表缓存都在 ~/.rustup
//    /~/.cargo，重定向会让它们重新下载（实测分钟级白等）。显式把
//    RUSTUP_HOME/CARGO_HOME 钉回真实位置，只有 dtcode 的 home_dir() 看到隔离 HOME。
const realHome =
  process.env.USERPROFILE ||
  (process.env.HOME && !process.env.HOME.startsWith("/") ? process.env.HOME : os.homedir());
const child = spawn(
  "cargo",
  ["run", "--bin", "dtcode", "--", "daemon", "start", "--http", `127.0.0.1:${PORT}`],
  {
    cwd: ROOT,
    env: {
      ...process.env,
      HOME,
      USERPROFILE: HOME,
      RUSTUP_HOME: process.env.RUSTUP_HOME ?? path.join(realHome, ".rustup"),
      CARGO_HOME: process.env.CARGO_HOME ?? path.join(realHome, ".cargo"),
    },
    stdio: ["ignore", "pipe", "inherit"],
    shell: process.platform === "win32",
  },
);

child.stdout.setEncoding("utf8");
// stdout 分片不保证整行到达——尾部缓冲跨 chunk 拼接后匹配（留 4KB 尾巴，
// daemon 启动后 stdout 很安静，不会无限增长）。
let tail = "";
child.stdout.on("data", (chunk) => {
  process.stdout.write(chunk);
  tail = (tail + chunk).slice(-4096);
  const m = tail.match(/WebUI \(daemon --http\): http:\/\/127\.0\.0\.1:\d+\/\?token=([0-9a-f-]+)/);
  if (m) {
    writeFileSync(TOKEN_FILE, m[1]);
    try {
      appendFileSync(path.join(HOME, "token-debug.log"), `${new Date().toISOString()} captured=${m[1].slice(0, 8)} pid=${child.pid}\n`);
    } catch {}
    tail = "";
  }
});

const shutdown = () => {
  if (child.pid && process.platform === "win32") {
    // cargo(sh) → dtcode 孙进程；/T 连树一起杀，防 daemon 残留占住 IPC socket。
    spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { shell: false });
  } else {
    child.kill("SIGTERM");
  }
  process.exit(0);
};
process.on("SIGINT", shutdown);
process.on("SIGTERM", shutdown);
child.on("exit", (code) => process.exit(code ?? 0));

// 4) bootstrap 交换在 Node 侧完成（不进浏览器）：whoami 就绪后消费 token
//    换 session cookie，直接产出现成的 Playwright storageState 文件——
//    spec 的所有 worker/测试零竞态复用同一 cookie，token 只被消费一次。
async function exchangeAndWriteState() {
  // 等 TCP 面就绪（WebUI 行打印在 bind 之前，需等 whoami 200）。
  for (let i = 0; i < 60; i++) {
    await new Promise((r) => setTimeout(r, 1000));
    try {
      const probe = await fetch(`http://127.0.0.1:${PORT}/daemon/whoami`);
      if (probe.ok) break;
    } catch {}
  }
  const token = readFileSync(TOKEN_FILE, "utf8").trim();
  const resp = await fetch(`http://127.0.0.1:${PORT}/?token=${token}`, {
    redirect: "manual",
  });
  const setCookie = resp.headers.get("set-cookie");
  // webui_root 交换成功返回 303（Redirect::to("/")），Set-Cookie 在重定向响应上。
  if (!setCookie) {
    console.error("[e2e-daemon] bootstrap exchange failed", resp.status);
    shutdown();
    return;
  }
  const value = /dtcode_webui=([^;]+)/.exec(setCookie)?.[1] ?? "";
  if (!value) {
    console.error("[e2e-daemon] set-cookie missing dtcode_webui");
    shutdown();
    return;
  }
  const state = {
    cookies: [
      {
        name: "dtcode_webui",
        value,
        domain: "127.0.0.1",
        path: "/",
        expires: -1,
        httpOnly: true,
        secure: false,
        sameSite: "Lax",
      },
    ],
    origins: [],
  };
  writeFileSync(STATE_FILE, JSON.stringify(state));
  console.log(`[e2e-daemon] storageState ready (${STATE_FILE})`);
}
exchangeAndWriteState().catch((e) => {
  console.error("[e2e-daemon] exchange error:", e);
  shutdown();
});
