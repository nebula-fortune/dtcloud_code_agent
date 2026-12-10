#!/usr/bin/env node
// 桌面端（Tauri + WebKitGTK）GUI 冒烟：通过 tauri-driver + WebKitWebDriver 驱动
// **真实窗口**，验证「应用能启动、UI 能渲染、快捷键能到达应用」。
//
// ## 为什么不用 xdotool
//
// WebKit 的 WebView 会忽略 X11 合成按键——`xdotool key` 的 XSendEvent 与 XTEST
// 两种路径都试过，焦点确认在应用窗口上仍然无效。WebDriver 走 WebKit 自己的自动化
// 协议，键盘事件能真正进入应用。
//
// ## 前置（仅 Linux）
//
//   sudo apt-get install -y webkit2gtk-driver
//   cargo install tauri-driver --version 2.1.0 --locked   # 2.2.0 要求 rustc 1.92
//
// 还需要可用的 DISPLAY——本脚本会启动真实窗口。
//
// ## 已验证的能力边界（2026-12 实测）
//
//   ✅ 创建会话 / 启动应用 / DOM 查询 / 点击与聚焦 / 快捷键 / 截图
//   ❌ **原生按键**产生的字符：WebDriver 的 keyDown/keyUp（成对或批量）与旧版
//      `/element/{id}/value` 都无法把字符插进 React 受控输入，value 恒为空。
//   ✅ **文字输入**：改用 `execute/sync` 走「原生 value setter + 派发 input
//      事件」——React 的 onChange 依赖原生 input 事件，状态因此真正更新
//      （实测：输入框显示文本、发送按钮由禁用转为可用）。所以**不需要**在
//      应用侧暴露任何 test hook，产品代码零改动。
//
// ## 用法
//
//   node scripts/desktop-smoke.mjs [--app <binary>] [--out <dir>] [--require]
//
//   --app      桌面二进制路径（默认 desktop/src-tauri/target/debug/dtcloud-code-desktop）
//   --out      截图输出目录（默认 /tmp/dtcode-desktop-smoke）
//   --require  前置缺失时以失败退出（供 CI 用）；默认仅提示并跳过

import { spawn } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const DEFAULT_APP = join(ROOT, "desktop/src-tauri/target/debug/dtcloud-code-desktop");
const DEFAULT_OUT = "/tmp/dtcode-desktop-smoke";
const DEFAULT_PORT = 4444;

/** 命令面板快捷键对应的修饰键（W3C 码点：\uE009 = Control）。 */
export const CONTROL = "\uE009";
export const PALETTE_KEY = "p";

/** 面板输入框的 CSS 选择器——用它判定「面板是否打开」。 */
export const PALETTE_SELECTOR = 'input[placeholder*="跳转到文件"]';

/** 可编辑输入框选择器（聊天框等）。 */
export const INPUT_SELECTOR = 'textarea, input[type="text"], input:not([type])';

/**
 * 通过「原生 value setter + 派发 input 事件」写入 React 受控输入框。
 *
 * 不能直接 `el.value = text`：受控组件的 onChange 只认**原生 setter 写入后由
 * 浏览器派发的 input 事件**。普通赋值会被 React 忽略（状态不变、重渲染即回退）。
 * WebDriver 的原生按键之所以失败，也是同一原因——按键没有产生 React 认得的
 * input 事件。
 */
export const SET_VALUE_SCRIPT = `
  const el = document.querySelector(arguments[0]);
  if (!el) return { ok: false, why: 'no-input' };
  const proto = el instanceof HTMLTextAreaElement
    ? HTMLTextAreaElement.prototype
    : HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, 'value').set;
  setter.call(el, arguments[1]);
  el.dispatchEvent(new Event('input', { bubbles: true }));
  return { ok: true, tag: el.tagName, value: el.value };
`;

export function parseArgs(argv) {
  const options = { app: DEFAULT_APP, out: DEFAULT_OUT, require: false, port: DEFAULT_PORT };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--require") {
      options.require = true;
      continue;
    }
    if (arg === "--app" || arg === "--out" || arg === "--port") {
      const value = argv[i + 1];
      if (!value) throw new Error(`${arg} 需要一个值`);
      const key = arg.slice(2);
      options[key] = key === "port" ? Number(value) : value;
      i += 1;
      continue;
    }
    throw new Error(`未知参数: ${arg}；用法见脚本头部注释`);
  }
  return options;
}

/**
 * 构造一个 W3C key chord 动作。
 *
 * 关键细节（踩过坑）：修饰键必须**先按下、最后松开**，且松开顺序与按下相反；
 * 主键必须是 keyDown 紧跟 keyUp 的成对事件。
 */
export function keyChordActions(mods, key, id = "kbd") {
  const actions = [];
  for (const mod of mods) actions.push({ type: "keyDown", value: mod });
  actions.push({ type: "keyDown", value: key });
  actions.push({ type: "keyUp", value: key });
  for (const mod of [...mods].reverse()) actions.push({ type: "keyUp", value: mod });
  return { actions: [{ type: "key", id, actions }] };
}

/**
 * 构造逐字符输入动作（每个字符 keyDown+keyUp 成对）。
 *
 * 保留但**不用于断言**：实测 WebKitWebDriver 下字符进不去 React 受控输入，
 * 详见脚本头部的能力边界。留着是为了将来 WebKit 修复后能直接启用。
 */
export function textActions(text, id = "typer") {
  const actions = [];
  for (const ch of text) {
    actions.push({ type: "keyDown", value: ch });
    actions.push({ type: "keyUp", value: ch });
  }
  return { actions: [{ type: "key", id, actions }] };
}

async function http(base, path, method = "GET", body) {
  const res = await fetch(`${base}${path}`, {
    method,
    headers: body ? { "content-type": "application/json" } : undefined,
    body: body ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  try {
    return JSON.parse(text);
  } catch {
    return { raw: text.slice(0, 400) };
  }
}

async function waitForPort(port, attempts = 60) {
  const url = `http://127.0.0.1:${port}/status`;
  for (let i = 0; i < attempts; i += 1) {
    try {
      await fetch(url, { signal: AbortSignal.timeout(500) });
      return true;
    } catch {
      await new Promise((r) => setTimeout(r, 250));
    }
  }
  return false;
}

function elementId(value) {
  return value?.elementId ?? value?.["element-6066-11e4-a52e-4f735466cecf"] ?? null;
}

async function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (err) {
    console.error(String(err.message ?? err));
    process.exitCode = 2;
    return;
  }

  const missing = [];
  if (!process.env.DISPLAY) missing.push("DISPLAY（需要可用 X 会话）");
  if (!existsSync(options.app)) {
    missing.push(`${options.app}（先跑 cargo build --manifest-path desktop/src-tauri/Cargo.toml）`);
  }
  for (const bin of ["tauri-driver", "WebKitWebDriver"]) {
    const found = spawn(bin, ["--help"], { stdio: "ignore" });
    const ok = await new Promise((r) => {
      found.on("error", () => r(false));
      found.on("exit", () => r(true));
    });
    if (!ok) missing.push(`${bin}（见脚本头部的前置安装命令）`);
  }
  if (missing.length) {
    const msg = `desktop-smoke 跳过，缺少前置：\n  - ${missing.join("\n  - ")}`;
    if (options.require) {
      console.error(msg);
      process.exitCode = 1;
    } else {
      console.log(`${msg}\n（这是提示而非失败；CI 中可加 --require 强制要求）`);
    }
    return;
  }

  mkdirSync(options.out, { recursive: true });
  const base = `http://127.0.0.1:${options.port}`;
  const steps = [];
  let driver;
  let sessionId = null;
  const shots = [];
  const shot = async (page, name) => {
    const r = await page("/screenshot");
    const file = join(options.out, `${name}.png`);
    if (r.value) {
      writeFileSync(file, Buffer.from(r.value, "base64"));
      shots.push(file);
      return true;
    }
    return false;
  };

  try {
    driver = spawn("tauri-driver", ["--port", String(options.port)], {
      stdio: ["ignore", "ignore", "inherit"],
    });
    if (!(await waitForPort(options.port))) {
      throw new Error(`tauri-driver 未在期望时间内监听 ${options.port}`);
    }
    steps.push("driver-ready");

    const session = await http(base, "/session", "POST", {
      capabilities: { alwaysMatch: { "tauri:options": { application: options.app } } },
    });
    sessionId = session.value?.sessionId;
    if (!sessionId) throw new Error(`创建会话失败: ${JSON.stringify(session).slice(0, 300)}`);
    steps.push("session-created");

    const page = (path, method = "GET", body) =>
      http(base, `/session/${sessionId}${path}`, method, body);

    // 1) 标题
    const title = (await page("/title")).value;
    if (title !== "DTCode") throw new Error(`窗口标题异常: ${title}`);
    steps.push("title-ok");

    // 2) UI 已渲染（按钮数量 > 0）
    //
    // 必须轮询等待：tauri-driver 拉起的是全新进程，WebView 还要去 devUrl
    // （或内嵌 dist）加载首屏；启动瞬间查 DOM 一定为空。此前无等待直接断言，
    // 稳定失败在「找不到任何 button」。
    const countButtons = async () => {
      const r = await page("/elements", "POST", { using: "css selector", value: "button" });
      return Array.isArray(r.value) ? r.value.length : 0;
    };
    let buttonCount = 0;
    for (let i = 0; i < 40 && buttonCount === 0; i += 1) {
      if (i > 0) await new Promise((r) => setTimeout(r, 500));
      buttonCount = await countButtons();
    }
    if (buttonCount === 0) {
      throw new Error("20 秒内界面仍未渲染出任何 button——检查 vite devUrl 是否可达、窗口是否白屏");
    }
    steps.push(`ui-rendered(${buttonCount} buttons)`);
    await shot(page, "1-initial");

    // 3) 命令面板未打开 → Ctrl+P → 已打开
    const before = await page("/elements", "POST", {
      using: "css selector",
      value: PALETTE_SELECTOR,
    });
    if (Array.isArray(before.value) && before.value.length > 0) {
      throw new Error("启动时命令面板就是打开的，无法验证快捷键");
    }
    await page("/actions", "POST", keyChordActions([CONTROL], PALETTE_KEY));
    await new Promise((r) => setTimeout(r, 900));
    const after = await page("/elements", "POST", {
      using: "css selector",
      value: PALETTE_SELECTOR,
    });
    if (!Array.isArray(after.value) || after.value.length === 0) {
      throw new Error("按 Ctrl+P 后命令面板未出现——键盘事件未到达应用");
    }
    steps.push("ctrl-p-opens-palette");
    await shot(page, "2-command-palette");

    // 4) 文字输入（execute/sync 路径）
    //
    // 断言方式是「独立回读」：写完文本后另走一次 WebDriver 的 property 读取，
    // 确认文本真的留在输入框里——只信 execute 的返回值等于自说自话。
    await page("/actions", "POST", keyChordActions([], "\uE00C")); // Esc 收起面板
    await new Promise((r) => setTimeout(r, 400));

    const typedText = "desktop-smoke";
    const typed = await page("/execute/sync", "POST", {
      script: SET_VALUE_SCRIPT,
      args: [INPUT_SELECTOR, typedText],
    });
    if (!typed.value?.ok) {
      throw new Error(`写入输入框失败: ${JSON.stringify(typed.value ?? typed).slice(0, 200)}`);
    }

    const inputs = await page("/elements", "POST", {
      using: "css selector",
      value: INPUT_SELECTOR,
    });
    const candidateIds = (inputs.value ?? []).map((e) => elementId(e)).filter(Boolean);
    let readBack = null;
    for (const id of candidateIds) {
      const v = await page(`/element/${id}/property/value`);
      if (v.value === typedText) {
        readBack = v.value;
        break;
      }
    }
    if (readBack !== typedText) {
      throw new Error(
        `输入框回读不一致：期望 ${typedText}，实际 ${JSON.stringify(readBack)}（共 ${candidateIds.length} 个候选输入框）`,
      );
    }
    steps.push("text-input-via-execute-sync");
    await shot(page, "3-typed");

    console.log("desktop-smoke 通过：");
    for (const step of steps) console.log(`  ✓ ${step}`);
    console.log(`截图目录: ${options.out}`);
    for (const file of shots) console.log(`  - ${file}`);
  } catch (err) {
    console.error(`desktop-smoke 失败: ${err.message ?? err}`);
    for (const step of steps) console.error(`  已完成: ${step}`);
    process.exitCode = 1;
  } finally {
    if (sessionId) await http(base, `/session/${sessionId}`, "DELETE").catch(() => {});
    if (driver) {
      driver.kill("SIGTERM");
      await new Promise((r) => {
        driver.once("exit", r);
        setTimeout(r, 3000);
      });
    }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await main();
}
