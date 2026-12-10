// desktop-smoke 的纯逻辑单测：只测动作构造与参数解析，不启动任何驱动或窗口
//（真实 GUI 冒烟见 scripts/desktop-smoke.mjs 与 package.json 的 smoke:desktop）。
//
// 重点是 W3C 动作的形状——我在实测中踩过两次：修饰键必须先按下最后松开，
// 主键必须 keyDown 紧跟 keyUp。这里把它钉死，避免以后改坏。

import assert from "node:assert/strict";
import test from "node:test";

import {
  CONTROL,
  PALETTE_KEY,
  PALETTE_SELECTOR,
  keyChordActions,
  parseArgs,
  textActions,
} from "./desktop-smoke.mjs";

test("keyChordActions 修饰键先按下、最后松开，主键成对", () => {
  const payload = keyChordActions([CONTROL], PALETTE_KEY);
  const actions = payload.actions[0].actions;
  assert.deepEqual(actions, [
    { type: "keyDown", value: CONTROL },
    { type: "keyDown", value: PALETTE_KEY },
    { type: "keyUp", value: PALETTE_KEY },
    { type: "keyUp", value: CONTROL },
  ]);
  assert.equal(payload.actions[0].type, "key");
});

test("keyChordActions 多修饰键按相反顺序松开", () => {
  const shift = "\uE008";
  const actions = keyChordActions([CONTROL, shift], "k").actions[0].actions;
  const downOrder = actions.filter((a) => a.type === "keyDown").map((a) => a.value);
  const upOrder = actions.filter((a) => a.type === "keyUp").map((a) => a.value);
  assert.deepEqual(downOrder, [CONTROL, shift, "k"]);
  // 松开：主键先松，修饰键按按下顺序的逆序松
  assert.deepEqual(upOrder, ["k", shift, CONTROL]);
});

test("textActions 每个字符都是 keyDown 紧跟 keyUp", () => {
  const actions = textActions("ab").actions[0].actions;
  assert.deepEqual(actions, [
    { type: "keyDown", value: "a" },
    { type: "keyUp", value: "a" },
    { type: "keyDown", value: "b" },
    { type: "keyUp", value: "b" },
  ]);
});

test("parseArgs 提供默认值", () => {
  const options = parseArgs([]);
  assert.equal(options.require, false);
  assert.equal(options.port, 4444);
  assert.match(options.app, /dtcloud-code-desktop$/);
  assert.match(options.out, /dtcode-desktop-smoke$/);
});

test("parseArgs 接受 --app/--out/--port/--require", () => {
  const options = parseArgs(["--app", "/x/app", "--out", "/tmp/o", "--port", "5555", "--require"]);
  assert.equal(options.app, "/x/app");
  assert.equal(options.out, "/tmp/o");
  assert.equal(options.port, 5555);
  assert.equal(options.require, true);
});

test("parseArgs 对未知参数与缺值报错", () => {
  assert.throws(() => parseArgs(["--nope"]), /未知参数/);
  assert.throws(() => parseArgs(["--app"]), /需要一个值/);
});

test("命令面板选择器指向真实占位符", () => {
  // 面板输入框的 placeholder 就是「跳转到文件...」，选择器依赖它判定面板是否打开。
  assert.match(PALETTE_SELECTOR, /跳转到文件/);
  assert.match(PALETTE_SELECTOR, /^input\[placeholder\*=/);
});
