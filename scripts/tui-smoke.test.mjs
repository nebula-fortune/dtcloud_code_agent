import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

import {
  SCENARIOS,
  blockOf,
  buildScript,
  evaluate,
  killOrphan,
  parseCli,
  parseProbeOutput,
  prepareScenario,
} from "./tui-smoke.mjs";

// 探针输出的形状：`===== 标签 =====`，然后是等待结果行，然后是屏幕行。
const probeOutput = [
  "===== startup =====",
  "[until ok]",
  "● READY BUILD │ Explorer",
  "",
  "===== step 1 打字 =====",
  "[until ok]",
  "│abc",
  "",
  "===== step 2 等一会儿 =====",
  "[settled 1500ms]",
  "│abc",
  "[normal] 不是等待结果的方括号行",
  "",
  "===== step 3 等不到 =====",
  '[until TIMEOUT wanted "COMPLETED"]',
  "│abc",
  "child exited: 0",
  "",
].join("\r\n");

test("parseProbeOutput splits blocks and keeps wait verdicts", () => {
  const result = parseProbeOutput(probeOutput);
  assert.deepEqual(
    result.blocks.map((b) => b.label),
    ["startup", "step 1 打字", "step 2 等一会儿", "step 3 等不到"],
  );
  assert.deepEqual(result.blocks[0].lines, ["● READY BUILD │ Explorer", ""]);
  assert.equal(result.blocks[0].wait, "[until ok]");
  assert.equal(result.blocks[2].wait, "[settled 1500ms]");
  // 只有紧跟标题的那一行是等待结果；屏幕里别的方括号行原样保留。
  assert.ok(result.blocks[2].lines.includes("[normal] 不是等待结果的方括号行"));
  assert.equal(result.blocks[3].wait, '[until TIMEOUT wanted "COMPLETED"]');
  assert.equal(result.final, "child exited: 0");
});

test("blockOf finds startup and numbered steps by prefix", () => {
  const result = parseProbeOutput(probeOutput);
  assert.equal(blockOf(result, "startup").label, "startup");
  // 「step 1 」带空格：不会把 step 10 当成 step 1。
  assert.equal(blockOf(result, 1).label, "step 1 打字");
  assert.equal(blockOf(result, 9), null);
});

test("buildScript writes tab-separated fields and keeps empty key fields", () => {
  const text = buildScript({
    steps: [
      { keys: "abc", label: "打字", until: "│abc" },
      { wait: 500, label: "等一会儿" },
    ],
  });
  assert.equal(text, "0\tabc\t打字\t│abc\n500\t\t等一会儿\t");
});

test("evaluate fails a step whose wait timed out", () => {
  const scenario = { steps: [{ keys: "abc", label: "打字", until: "COMPLETED" }] };
  const result = parseProbeOutput('===== step 1 打字 =====\n[until TIMEOUT wanted "COMPLETED"]\n│abc\nchild still running → killed\n');
  const failures = evaluate(result, scenario, { mock: [], git: {} });
  assert.equal(failures.length, 1);
  assert.equal(failures[0].check, "step 1 等待「COMPLETED」");
  assert.equal(failures[0].detail, '[until TIMEOUT wanted "COMPLETED"]');
});

test("evaluate checks contains, lacks, ownLines and linePrefixes", () => {
  const scenario = {
    steps: [],
    expects: [
      {
        step: "startup",
        contains: ["资源管理器"],
        lacks: ["aabbcc"],
        ownLines: [["/btw — 旁路问答", "/btw discard 丢弃旁路会话"]],
        linePrefixes: ["┌ 执行模式", "└"],
      },
    ],
  };
  const good = parseProbeOutput(
    ["===== startup =====", "[until ok]", " 资源管理器  0 │", "▌ /btw — 旁路问答", "  /btw discard 丢弃旁路会话", "┌ 执行模式 ───┐", "└────────────┘"].join("\n"),
  );
  assert.deepEqual(evaluate(good, scenario, { mock: [], git: {} }), []);

  // 两段帮助文字糊在同一行 → ownLines 失败；输入框只剩顶边 → linePrefixes 失败。
  const bad = parseProbeOutput(
    ["===== startup =====", "[until ok]", " 资源管理器  0 │ aabbcc", "▌ /btw — 旁路问答 /btw discard 丢弃旁路会话", "┌ 执行模式 ───┐"].join("\n"),
  );
  const failures = evaluate(bad, scenario, { mock: [], git: {} });
  assert.deepEqual(
    failures.map((f) => f.check),
    [
      'startup 不应包含 "aabbcc"',
      'startup 应各自成行 ["/btw — 旁路问答","/btw discard 丢弃旁路会话"]',
      'startup 应有以 "└" 开头的行',
    ],
  );
  // 失败项带上屏幕摘录，报告里能直接看到当时屏幕长什么样。
  assert.match(failures[2].detail, /┌ 执行模式 ───┐/);

  // 断言指向不存在的块：视为全部不满足，而不是静默通过。
  const missing = parseProbeOutput("===== startup =====\n[until ok]\n● READY\n");
  assert.deepEqual(evaluate(missing, { steps: [{ label: "x" }], expects: [{ step: 1, contains: ["a"] }] }, { mock: [], git: {} }).map((f) => f.check), [
    "step 1 应包含 \"a\"",
  ]);
});

test("evaluate checks the exit code, git state and mock log", () => {
  const scenario = {
    steps: [],
    expectExit: 0,
    git: { ahead: 0, clean: true, remoteSubject: "我来创建一个问候文件。" },
    mock: { requests: 4, tools: ["write_file", "Bash"] },
  };
  const result = parseProbeOutput("===== startup =====\n[until ok]\n● READY\nchild exited: 0\n");
  const healthy = {
    mock: [{ tools: [] }, { tools: ["write_file"] }, { tools: [] }, { tools: ["Bash"] }],
    git: { ahead: "0", status: "", remoteSubject: "我来创建一个问候文件。" },
  };
  assert.deepEqual(evaluate(result, scenario, healthy), []);

  const broken = { mock: [{ tools: ["write_file"] }], git: { ahead: "1", status: " M x", remoteSubject: "init" } };
  assert.deepEqual(
    evaluate(result, scenario, broken).map((f) => f.check),
    [
      "本地领先上游 0 个提交",
      "工作区干净（改动已自动提交）",
      '远端最新提交标题 "我来创建一个问候文件。"',
      "模型收到 4 个请求",
      '模型调用的工具 ["write_file","Bash"]',
    ],
  );
  // 工具顺序颠倒也算不等（提交 → 推送 → 测试 的次序是被断言的一部分）。
  const reordered = { mock: [{ tools: ["Bash"] }, { tools: [] }, { tools: [] }, { tools: ["write_file"] }], git: healthy.git };
  assert.deepEqual(evaluate(result, scenario, reordered).map((f) => f.check), ['模型调用的工具 ["write_file","Bash"]']);

  const killed = parseProbeOutput("===== startup =====\n[until ok]\n● READY\nchild still running → killed\n");
  assert.equal(evaluate(killed, scenario, healthy)[0].check, "TUI 应以退出码 0 自行退出");
});

test("every scenario is well-formed", () => {
  // 与探针 parse_keys 支持的转义一致：\r \t \e \\ 与 \xHH（可带 [A / [B 表示方向键）。
  const allowedEscape = /^\\(?:[rte\\]|x[0-9a-f]{2}(?:\[[AB])?)$/;
  const escapeToken = /(\\(?:x[0-9a-f]{2}(?:\[[AB])?|[a-z\\]))/;
  for (const [name, scenario] of Object.entries(SCENARIOS)) {
    assert.ok(scenario.summary, `${name} 需要一句话说明`);
    assert.ok(Object.hasOwn(SCENARIOS, name));
    assert.ok(["pty", "conhost"].includes(scenario.probe), `${name} 的探针类型`);
    const labels = new Set();
    for (const step of scenario.steps) {
      assert.ok(step.label && !labels.has(step.label), `${name} 的步骤标签唯一：${step.label}`);
      labels.add(step.label);
      // 标签会进 `===== step N <标签> =====` 标题，不能带「=====」或制表符。
      assert.ok(!/[=\t\r\n]/.test(step.label), `${name} 的步骤标签不能含等号/制表符/换行：${step.label}`);
      assert.ok(step.keys || step.until === undefined, `${name}/${step.label} 没有按键就不该有等待条件`);
      // 按键只能是普通字符加白名单里的转义，避免脚本里出现写错的转义（如把 \n 当回车）。
      for (const token of (step.keys ?? "").split(escapeToken).filter(Boolean)) {
        assert.ok(!token.startsWith("\\") || allowedEscape.test(token), `${name}/${step.label} 里的转义 ${token}`);
      }
    }
    for (const expect of scenario.expects ?? []) {
      assert.ok(
        expect.step === "startup" || (Number.isInteger(expect.step) && expect.step >= 1 && expect.step <= scenario.steps.length),
        `${name} 的断言指向存在的步骤：${expect.step}`,
      );
      assert.ok(
        ["contains", "lacks", "ownLines", "linePrefixes"].some((kind) => (expect[kind] ?? []).length > 0),
        `${name} 第 ${expect.step} 步的断言不能是空的`,
      );
    }
  }
  // 每个探针至少有一个场景，否则那种路径没有被覆盖。
  assert.deepEqual(new Set(Object.values(SCENARIOS).map((s) => s.probe)), new Set(["pty", "conhost"]));
});

test("parseCli accepts the documented options and rejects unknown scenarios", () => {
  assert.deepEqual(parseCli(["--only", "basics,approval", "--keep"]), {
    list: false,
    keep: true,
    require: false,
    verbose: false,
    only: ["basics", "approval"],
  });
  assert.deepEqual(parseCli([]).only, []);
  assert.throws(() => parseCli(["--only", "nope"]), /unknown scenario: nope/);
  assert.throws(() => parseCli(["--wat"]), /unknown option/);
  assert.throws(() => parseCli(["--only"]), /--only 需要/);
  assert.throws(() => parseCli(["--build"]), /unknown option/);
});

test("killOrphan only kills a process for a well-formed pid file", () => {
  const root = mkdtempSync(path.join(os.tmpdir(), "tui-smoke-pid-"));
  const calls = [];
  const run = (exe, args) => calls.push([exe, ...args]);
  try {
    const pidFile = path.join(root, "child.pid");
    // 探针还没来得及写 PID 文件就被杀：什么都不做。
    assert.equal(killOrphan(pidFile, run), false);
    // 文件内容不是 PID（半截写入、垃圾）：不能拿去 taskkill。
    writeFileSync(pidFile, "abc");
    assert.equal(killOrphan(pidFile, run), false);
    writeFileSync(pidFile, "0");
    assert.equal(killOrphan(pidFile, run), false);
    assert.deepEqual(calls, []);
    writeFileSync(pidFile, "4242\n");
    assert.equal(killOrphan(pidFile, run), true);
    assert.deepEqual(calls, [["taskkill", "/PID", "4242", "/T", "/F"]]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("prepareScenario writes an isolated config and a git repo with a bare remote", () => {
  const root = mkdtempSync(path.join(os.tmpdir(), "tui-smoke-test-"));
  try {
    const paths = prepareScenario(root, "demo", { git: true, config: ["[ui]", "status_git = false"] }, 18765);
    const config = readFileSync(path.join(paths.home, ".dtcloud-code", "config.toml"), "utf8");
    assert.match(config, /base_url = "http:\/\/127\.0\.0\.1:18765\/v1"/);
    assert.match(config, /\[ui\]\nstatus_git = false/);
    const gitAt = (args) => execFileSync("git", ["-C", paths.cwd, ...args], { encoding: "utf8" }).trim();
    assert.equal(gitAt(["rev-parse", "--abbrev-ref", "HEAD"]), "feat/smoke");
    assert.equal(gitAt(["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]), "origin/feat/smoke");
    assert.equal(gitAt(["rev-list", "--count", "@{u}..HEAD"]), "0");
    // 身份与「不签名」设在仓库本地，不依赖开发机的全局 git 配置。
    assert.equal(gitAt(["config", "--local", "commit.gpgsign"]), "false");

    // 不需要 git 的场景：工作区就是个普通目录，没有仓库也没有裸远端。
    const plain = prepareScenario(root, "plain", {}, 18766);
    assert.equal(existsSync(path.join(plain.cwd, ".git")), false);
    assert.equal(existsSync(path.join(plain.dir, "remote.git")), false);
    assert.equal(readFileSync(path.join(plain.home, ".dtcloud-code", "config.toml"), "utf8").includes("[ui]"), false);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
