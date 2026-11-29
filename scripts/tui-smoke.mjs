#!/usr/bin/env node

// TUI 冒烟：在伪终端 / 传统控制台里驱动真实的 dtcode 二进制，对着屏幕原文和
// 工作区状态做断言。这些交互没有别的办法自动验证——单测里的事件是手工构造
// 的，渲染断言又通常先把空白归一，按键重复、丢空格、浮层花屏这类问题只有
// 真实跑一遍才看得出来。
//
// 用法：npm run smoke:tui -- [--list] [--only a,b] [--keep] [--verbose]
// 只在 Windows 上运行；别的平台上报告「跳过」并以 0 退出（除非加 --require）。
// 场景与断言见下方 SCENARIOS；按键脚本的写法见 tui-smoke/probe/src/lib.rs。

import { spawn, spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.dirname(HERE);
export const SMOKE_DIR = path.join(HERE, "tui-smoke");
const EXE = process.platform === "win32" ? ".exe" : "";
/** 探针二进制：`pty` 走 ConPTY（Windows Terminal / VS Code），`conhost` 走传统控制台。 */
export const PROBES = {
  pty: path.join(SMOKE_DIR, "probe", "target", "debug", `tui-probe${EXE}`),
  conhost: path.join(SMOKE_DIR, "probe", "target", "debug", `conhost-probe${EXE}`),
};
const DTCODE_EXE = path.join(REPO, "target", "debug", `dtcode${EXE}`);
const BRANCH = "feat/smoke";

export function isMainModule(moduleUrl, scriptPath) {
  return Boolean(scriptPath) && moduleUrl === pathToFileURL(scriptPath).href;
}

// ── 按键写法（与探针脚本的转义一致） ──
const ENTER = "\\r";
const TAB = "\\t";
const ESC = "\\e";
const CTRL_SLASH = "\\x1f"; // ConPTY 下到达形态是 Char('-') + SHIFT|CONTROL，传统控制台下是 Char('/') + CONTROL
const BACKSPACE = "\\x7f";
const CLEAR = BACKSPACE.repeat(3);

/** 一个带工具调用的完整 agent turn（模型写文件 → 收尾）之后出现的下一步建议。 */
const SUGGESTION = "运行测试，验证以上修改";

export const SCENARIOS = {
  basics: {
    summary: "打字不翻倍、提示的空格与换行、/btw 与 Ctrl+/、Esc 双击保护",
    probe: "pty",
    settleMs: 1000,
    expectExit: 0,
    steps: [
      { keys: "abc", label: "打字", until: "│abc" },
      { wait: 200, keys: `${CLEAR}/autopilot status${ENTER}`, label: "状态命令", until: "本轮链" },
      { keys: `!false${ENTER}`, label: "失败的本地命令", until: "命令错误" },
      { keys: `/btw${ENTER}`, label: "/btw 帮助", until: "旁路会话为只读工具集" },
      { keys: CTRL_SLASH, label: "没有旁路会话时按 Ctrl+/", until: "没有旁路会话" },
      { keys: `/btw what is this${ENTER}`, label: "旁路提问", until: "旁路回答已生成" },
      { keys: CTRL_SLASH, label: "Ctrl+/ 切回主视图", until: "已切换到主会话视图" },
      { keys: ESC, label: "单按 Esc" },
      { keys: ESC, label: "两秒内再按 Esc" },
    ],
    expects: [
      // 松开事件未过滤时每个键生效两次：abc → aabbcc。
      { step: 1, contains: ["│abc"], lacks: ["aabbcc"] },
      // 词间空格曾被吞（"autopilotstatus"）；系统消息里的 SGR 转义曾被逐格排版（"自动驾驶:关     闭"）。
      {
        step: 2,
        contains: ["/autopilot status", "自动驾驶: 关闭（本轮链 0/10 轮）"],
        lacks: ["/autopilotstatus", "自动驾驶:关"],
      },
      { step: 3, contains: ["命令错误: program not found"], lacks: ["命令错误:program"] },
      // 多行帮助按行分开，而不是糊成一行。
      { step: 4, ownLines: [["/btw — 旁路问答", "/btw discard 丢弃旁路会话"]] },
      { step: 5, contains: ["没有旁路会话——用 /btw <问题> 开启临时旁路问答。"] },
      { step: 6, contains: ["旁路问答 · Ctrl+/ 回主线", "旁路回答已生成"] },
      { step: 7, contains: ["已切换到主会话视图", "┌ 执行模式"], lacks: ["┌ 旁路问答"] },
      { step: 8, contains: ["再按一次 Esc 退出", "● READY"] },
    ],
  },

  autopilot: {
    summary: "自动驾驶：真实写文件 → 自动提交 → 自动推送 → 接受建议 → 第 2 轮 → 停链",
    probe: "pty",
    // `git` 既是「准备一个带裸远端的仓库」的开关，也是跑完后对仓库状态的断言。
    git: { ahead: 0, clean: true, remoteSubject: "我来创建一个问候文件。" },
    untilTimeoutMs: 60_000,
    steps: [
      { keys: `/mode yolo${ENTER}`, label: "切到 yolo", until: "yolo" },
      { keys: `/autopilot on${ENTER}`, label: "开启自动驾驶", until: "自动驾驶已开启" },
      { keys: `please add a greeting file${ENTER}`, label: "第 1 轮", until: "没有更多建议" },
      { keys: `/autopilot status${ENTER}`, label: "链结束后的状态", until: "本轮链 1/10" },
    ],
    expects: [
      { step: 1, contains: ["yolo"] },
      { step: 2, contains: ["自动驾驶已开启"] },
      {
        // 自动推送曾因 turn 摘要在判断之前被取走而从未生效（本地领先、远端不动、没有提示）。
        step: 3,
        contains: [
          "♾ ⇪ 已推送 feat/smoke → (1 commit)",
          `♾ 自动驾驶 #1：${SUGGESTION}`,
          "♾ 自动驾驶：没有更多建议，本轮链完成。",
          "♾ 自动驾驶",
        ],
      },
      { step: 4, contains: ["自动驾驶: 开启（本轮链 1/10 轮）"] },
    ],
    // 两次模型调用的工具：write_file（第 1 轮）与 Bash（第 2 轮）；共 4 个请求。
    mock: { requests: 4, tools: ["write_file", "Bash"] },
  },

  approval: {
    summary: "默认 BUILD 模式下回答一次授权之后，输入框与状态栏必须完整",
    probe: "pty",
    untilTimeoutMs: 30_000,
    steps: [
      { keys: `run the smoke check${ENTER}`, label: "触发 Bash 授权", until: "需要授权" },
      { keys: "1", label: "允许一次", until: "COMPLETED" },
    ],
    expects: [
      { step: 1, contains: ["需要授权: Bash", "1=一次"] },
      {
        // 审批浮层直接画在屏幕上，关闭后清掉的那一片不会被 ratatui 的差量重画
        // （曾表现为输入框只剩顶边、状态栏成了「Explo er … Th me」）。
        step: 2,
        contains: ["● COMPLETED BUILD", "Explorer ^J Panel", "Theme ^V Paste", "tokens "],
        linePrefixes: ["┌ 执行模式", "│", "└"],
        lacks: ["需要授权", "Explo er", "Th me"],
      },
    ],
    mock: { requests: 2, tools: ["Bash"] },
  },

  suggestion: {
    summary: "手动建议：出现 → Tab 填入且不切模式 → 回车真的执行",
    probe: "pty",
    untilTimeoutMs: 30_000,
    steps: [
      { keys: `please add a greeting file${ENTER}`, label: "第 1 轮", until: "Tab 填入" },
      { keys: TAB, label: "Tab 接受建议", until: "!Tab 填入" },
      { keys: ENTER, label: "提交建议", until: "需要授权" },
      { keys: "1", label: "允许一次", until: "COMPLETED" },
    ],
    expects: [
      { step: 1, contains: [SUGGESTION, "⇥Tab 填入"] },
      // Tab 被建议接管：填入输入框、模式不变（否则会切到规划模式）。
      { step: 2, contains: [`│${SUGGESTION}`, "┌ 执行模式"], lacks: ["Tab 填入", "规划模式"] },
      { step: 3, contains: ["需要授权: Bash"] },
      { step: 4, contains: ["● COMPLETED BUILD"] },
    ],
    mock: { requests: 4, tools: ["write_file", "Bash"] },
  },

  "ui-toggles": {
    summary: "[ui] 三个信息段全关后，状态栏只剩状态点与活动标记",
    probe: "pty",
    config: ["[ui]", "status_shortcuts = false", "status_git = false", "status_tokens = false"],
    steps: [],
    expects: [{ step: "startup", contains: ["● READY BUILD"], lacks: ["Explorer", "tokens", "⎇"] }],
  },

  "legacy-basics": {
    summary: "传统控制台（Windows 10 从 cmd 启动走的那条路径）：打字、Ctrl+/、Esc 双击",
    probe: "conhost",
    settleMs: 1000,
    expectExit: 0,
    steps: [
      { keys: "abc", label: "打字", until: "│abc" },
      { wait: 200, keys: `${CLEAR}/autopilot status${ENTER}`, label: "状态命令", until: "本轮链" },
      { keys: `/btw hi there${ENTER}`, label: "旁路提问", until: "旁路回答已生成" },
      { keys: CTRL_SLASH, label: "Ctrl+/ 切回主视图", until: "已切换到主会话视图" },
      { keys: ESC, label: "单按 Esc" },
      { keys: ESC, label: "两秒内再按 Esc" },
    ],
    expects: [
      { step: 1, contains: ["│abc"], lacks: ["aabbcc"] },
      { step: 2, contains: ["自动驾驶: 关闭（本轮链 0/10 轮）"], lacks: ["自动驾驶:关"] },
      { step: 3, contains: ["┌ 旁路问答"] },
      { step: 4, contains: ["已切换到主会话视图", "┌ 执行模式"], lacks: ["┌ 旁路问答"] },
      { step: 5, contains: ["再按一次 Esc 退出"] },
    ],
  },
};

/** 把场景写成探针脚本文本。 */
export function buildScript(scenario) {
  return scenario.steps
    .map((step) => [String(step.wait ?? 0), step.keys ?? "", step.label ?? "", step.until ?? ""].join("\t"))
    .join("\n");
}

/** 解析探针输出：按 `===== <标签> =====` 分块，记住每块的等待结果与最后的进程结论。 */
export function parseProbeOutput(text) {
  const blocks = [];
  let current = null;
  let final = null;
  for (const line of text.split(/\r?\n/)) {
    const header = /^===== (.+?) =====$/.exec(line);
    if (header) {
      current = { label: header[1], wait: "", lines: [] };
      blocks.push(current);
      continue;
    }
    if (!current) continue;
    const verdict = /^child (?:exited.*|still running.*)$/.exec(line);
    if (verdict) {
      final = line.trim();
      current = null;
      continue;
    }
    if (current.wait === "" && /^\[(?:until|settled)/.test(line)) {
      current.wait = line.trim();
      continue;
    }
    current.lines.push(line.replace(/\s+$/, ""));
  }
  return { blocks, final };
}

/** 取一块屏幕：`"startup"` 或步骤序号（从 1 起）。 */
export function blockOf(result, ref) {
  if (ref === "startup") return result.blocks.find((b) => b.label === "startup") ?? null;
  return result.blocks.find((b) => b.label.startsWith(`step ${ref} `)) ?? null;
}

/** `ownLines`：每一段文字都在屏幕上，且没有任何一行同时包含其中两段（即各自成行）。 */
function onSeparateLines(lines, needles) {
  const text = lines.join("\n");
  return needles.every((n) => text.includes(n)) && lines.every((line) => needles.filter((n) => line.includes(n)).length < 2);
}

/**
 * 对照场景的期望评估一次探针输出。返回失败项列表（空数组 = 通过）。
 * `state` 是场景跑完后的工作区状态（git / mock 日志）。
 */
export function evaluate(result, scenario, state) {
  const failures = [];
  const block = (ref) => blockOf(result, ref);
  const screenOf = (ref) => block(ref)?.lines ?? [];

  // 每个写了等待条件的步骤都必须真的等到，而不是超时后凑合往下走。
  scenario.steps.forEach((step, index) => {
    if (!step.until) return;
    const verdict = block(index + 1)?.wait ?? "(missing)";
    if (!verdict.startsWith("[until ok]")) failures.push({ check: `step ${index + 1} 等待「${step.until}」`, detail: verdict });
  });

  for (const expect of scenario.expects ?? []) {
    const lines = screenOf(expect.step);
    const text = lines.join("\n");
    const where = expect.step === "startup" ? "startup" : `step ${expect.step}`;
    for (const needle of expect.contains ?? []) {
      if (!text.includes(needle)) failures.push({ check: `${where} 应包含 ${JSON.stringify(needle)}`, detail: screenExcerpt(lines) });
    }
    for (const needle of expect.lacks ?? []) {
      if (text.includes(needle)) failures.push({ check: `${where} 不应包含 ${JSON.stringify(needle)}`, detail: screenExcerpt(lines) });
    }
    for (const needles of expect.ownLines ?? []) {
      if (!onSeparateLines(lines, needles)) failures.push({ check: `${where} 应各自成行 ${JSON.stringify(needles)}`, detail: screenExcerpt(lines) });
    }
    for (const prefix of expect.linePrefixes ?? []) {
      if (!lines.some((line) => line.trimStart().startsWith(prefix))) {
        failures.push({ check: `${where} 应有以 ${JSON.stringify(prefix)} 开头的行`, detail: screenExcerpt(lines) });
      }
    }
  }

  if (typeof scenario.expectExit === "number" && result.final !== `child exited: ${scenario.expectExit}`) {
    failures.push({ check: `TUI 应以退出码 ${scenario.expectExit} 自行退出`, detail: result.final ?? "(no verdict)" });
  }
  if (scenario.git) {
    if (scenario.git.ahead !== undefined && state.git.ahead !== String(scenario.git.ahead)) {
      failures.push({ check: `本地领先上游 ${scenario.git.ahead} 个提交`, detail: `实际 ${state.git.ahead}` });
    }
    if (scenario.git.clean && state.git.status.trim() !== "") {
      failures.push({ check: "工作区干净（改动已自动提交）", detail: state.git.status.trim() });
    }
    if (scenario.git.remoteSubject && state.git.remoteSubject !== scenario.git.remoteSubject) {
      failures.push({ check: `远端最新提交标题 ${JSON.stringify(scenario.git.remoteSubject)}`, detail: JSON.stringify(state.git.remoteSubject) });
    }
  }
  if (scenario.mock) {
    if (scenario.mock.requests !== undefined && state.mock.length !== scenario.mock.requests) {
      failures.push({ check: `模型收到 ${scenario.mock.requests} 个请求`, detail: `实际 ${state.mock.length}` });
    }
    if (scenario.mock.tools) {
      const tools = state.mock.flatMap((entry) => entry.tools ?? []);
      if (JSON.stringify(tools) !== JSON.stringify(scenario.mock.tools)) {
        failures.push({ check: `模型调用的工具 ${JSON.stringify(scenario.mock.tools)}`, detail: JSON.stringify(tools) });
      }
    }
  }
  return failures;
}

function screenExcerpt(lines) {
  const kept = lines.filter((line) => line.trim() !== "").slice(-40);
  return kept.length ? `\n      ${kept.join("\n      ")}` : "(空屏幕)";
}

// ── 环境 ──

function git(cwd, args) {
  const out = spawnSync("git", ["-C", cwd, ...args], { encoding: "utf8" });
  if (out.status !== 0) throw new Error(`git ${args.join(" ")} failed: ${out.stderr}`);
  return out.stdout;
}

/** 场景的隔离环境：独立 HOME（配置 + 数据目录）和工作区；需要时带上 git 仓库与裸远端。 */
export function prepareScenario(root, name, scenario, port) {
  const dir = path.join(root, name);
  const home = path.join(dir, "home");
  const cwd = path.join(dir, "ws");
  mkdirSync(path.join(home, ".dtcloud-code"), { recursive: true });
  mkdirSync(cwd, { recursive: true });
  writeFileSync(
    path.join(home, ".dtcloud-code", "config.toml"),
    [
      "[[providers]]",
      'name = "mock"',
      'kind = "openai"',
      `base_url = "http://127.0.0.1:${port}/v1"`,
      'model = "mock-model"',
      'api_key = "sk-test"',
      "",
      ...(scenario.config ?? []),
      "",
    ].join("\n"),
  );
  if (scenario.git) {
    // 自动提交需要身份，自动推送需要上游；master/main 会被拒推，所以用工作分支。
    // 身份与「不签名」都设在仓库本地：不依赖开发机的全局 git 配置（开了
    // commit.gpgsign 的机器上，签名会卡住或失败）。
    git(dir, ["init", "-q", "-b", BRANCH, "ws"]);
    git(cwd, ["-c", "user.name=Smoke", "-c", "user.email=smoke@example.com", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "init"]);
    git(cwd, ["config", "user.name", "Smoke"]);
    git(cwd, ["config", "user.email", "smoke@example.com"]);
    git(cwd, ["config", "commit.gpgsign", "false"]);
    git(dir, ["init", "-q", "--bare", "remote.git"]);
    git(cwd, ["remote", "add", "origin", path.join(dir, "remote.git")]);
    git(cwd, ["push", "-q", "-u", "origin", BRANCH]);
  }
  return { dir, home, cwd };
}

export function collectState(paths, scenario, mockLog) {
  const mock = existsSync(mockLog)
    ? readFileSync(mockLog, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line))
    : [];
  const gitState = { ahead: "", status: "", remoteSubject: "" };
  if (scenario.git) {
    const run = (args) => spawnSync("git", ["-C", paths.cwd, ...args], { encoding: "utf8" }).stdout;
    gitState.ahead = run(["rev-list", "--count", "@{u}..HEAD"]).trim();
    gitState.status = run(["status", "--porcelain"]);
    gitState.remoteSubject = git(path.join(paths.dir, "remote.git"), ["log", "-1", "--format=%s", BRANCH]).trim();
  }
  return { mock, git: gitState };
}

function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

async function startMock(port, logPath) {
  const child = spawn(process.execPath, [path.join(SMOKE_DIR, "mock-llm.mjs"), String(port), logPath], {
    stdio: "ignore",
  });
  const deadline = Date.now() + 15_000;
  for (;;) {
    const up = await new Promise((resolve) => {
      const socket = net.connect(port, "127.0.0.1");
      socket.once("connect", () => {
        socket.end();
        resolve(true);
      });
      socket.once("error", () => resolve(false));
    });
    if (up) return child;
    if (Date.now() > deadline) {
      child.kill();
      throw new Error("mock 模型服务没有在 15 秒内启动");
    }
    await new Promise((resolve) => setTimeout(resolve, 150));
  }
}

function build(manifestArgs, what) {
  console.log(`building ${what} …`);
  const out = spawnSync("cargo", ["build", "--quiet", ...manifestArgs], { cwd: REPO, encoding: "utf8" });
  if (out.status !== 0) throw new Error(`构建 ${what} 失败：\n${out.stderr}`);
}

/** 探针被杀（超时）时被测进程多半还活着：按探针留下的 PID 收掉，不留隐藏的孤儿窗口。 */
export function killOrphan(pidFile, run = spawnSync) {
  if (!existsSync(pidFile)) return false;
  const pid = readFileSync(pidFile, "utf8").trim();
  if (!/^[1-9]\d*$/.test(pid)) return false;
  run("taskkill", ["/PID", pid, "/T", "/F"], { stdio: "ignore" });
  return true;
}

export function parseCli(argv) {
  const options = { list: false, keep: false, require: false, verbose: false, only: [] };
  for (let index = 0; index < argv.length; index += 1) {
    const item = argv[index];
    if (item === "--list") options.list = true;
    else if (item === "--keep") options.keep = true;
    else if (item === "--require") options.require = true;
    else if (item === "--verbose") options.verbose = true;
    else if (item === "--only") {
      const value = argv[index + 1];
      if (!value || value.startsWith("--")) throw new Error("--only 需要逗号分隔的场景名");
      options.only = value.split(",").map((name) => name.trim()).filter(Boolean);
      index += 1;
    } else throw new Error(`unknown option: ${item}`);
  }
  const unknown = options.only.filter((name) => !Object.hasOwn(SCENARIOS, name));
  if (unknown.length) throw new Error(`unknown scenario: ${unknown.join(", ")}（可用：${Object.keys(SCENARIOS).join(", ")}）`);
  return options;
}

async function main() {
  const options = parseCli(process.argv.slice(2));
  if (options.list) {
    for (const [name, scenario] of Object.entries(SCENARIOS)) {
      console.log(`${name.padEnd(16)} [${scenario.probe}] ${scenario.summary}`);
    }
    return;
  }
  if (process.platform !== "win32") {
    console.log("smoke:tui 只在 Windows 上运行（两条被测的输入路径都是 Windows 的）——跳过。");
    if (options.require) process.exitCode = 1;
    return;
  }
  // 每次都走一遍 cargo build：新鲜时是不到一秒的空跑，换来的是「测的一定是
  // 当前源码」——只在二进制缺失时才构建的话，改了 Rust 代码后跑的仍是旧程序。
  // 探针用 --locked 构建：一次测试运行不会改写入库的锁文件。
  build(["--manifest-path", path.join(SMOKE_DIR, "probe", "Cargo.toml"), "--locked"], "探针");
  build(["-p", "dtcloud-code-cli", "--bin", "dtcode"], "dtcode 调试版");

  const names = options.only.length ? options.only : Object.keys(SCENARIOS);
  const root = path.join(os.tmpdir(), `dt-tui-smoke-${process.pid}-${Date.now()}`);
  mkdirSync(root, { recursive: true });
  const mockLog = path.join(root, "mock.jsonl");
  const port = await freePort();
  const mock = await startMock(port, mockLog);

  let failed = 0;
  try {
    for (const name of names) {
      const scenario = SCENARIOS[name];
      console.log(`\n▶ ${name} — ${scenario.summary}`);
      const paths = prepareScenario(root, name, scenario, port);
      writeFileSync(mockLog, "");
      const scriptPath = path.join(paths.dir, "steps.txt");
      writeFileSync(scriptPath, buildScript(scenario));
      const pidFile = path.join(paths.dir, "child.pid");
      const probe = spawnSync(PROBES[scenario.probe], [
        "--exe", DTCODE_EXE,
        "--cwd", paths.cwd,
        "--home", paths.home,
        "--script", scriptPath,
        "--settle-ms", String(scenario.settleMs ?? 1500),
        "--until-timeout-ms", String(scenario.untilTimeoutMs ?? 30_000),
        "--startup-until", "READY",
        "--pid-file", pidFile,
      ], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024, timeout: (scenario.untilTimeoutMs ?? 30_000) * (scenario.steps.length + 2) });
      if (probe.status !== 0) {
        failed += 1;
        // 超时时 status 为 null：探针被杀，屏幕结论无从谈起。
        const why = probe.error?.code === "ETIMEDOUT" ? "探针超时未结束" : probe.signal ? `signal ${probe.signal}` : `${probe.status}`;
        console.log(`FAIL 探针异常退出（${why}）：${(probe.stderr || "").trim()}`);
        killOrphan(pidFile);
        continue;
      }
      const result = parseProbeOutput(probe.stdout);
      if (options.verbose) console.log(probe.stdout);
      const state = collectState(paths, scenario, mockLog);
      const failures = evaluate(result, scenario, state);
      const waitChecks = scenario.steps.filter((step) => step.until).length;
      if (failures.length === 0) {
        console.log(`PASS  ${waitChecks} 个等待 + ${scenario.expects?.length ?? 0} 组屏幕断言`);
      } else {
        failed += 1;
        for (const failure of failures) console.log(`FAIL  ${failure.check}\n      ${failure.detail}`);
        if (!options.verbose) console.log("      （加 --verbose 查看完整屏幕；加 --keep 保留现场）");
      }
    }
  } finally {
    mock.kill();
    if (options.keep) console.log(`\n现场保留在 ${root}`);
    else rmSync(root, { recursive: true, force: true });
  }
  const total = names.length;
  console.log(`\nTUI smoke: ${total - failed} passed, ${failed} failed`);
  if (failed) process.exitCode = 1;
}

if (isMainModule(import.meta.url, process.argv[1])) {
  main().catch((error) => {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 1;
  });
}
