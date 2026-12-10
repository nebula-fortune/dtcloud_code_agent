// check-i18n-unused 的判定逻辑单测。
//
// 重点是**跨包引用**：desktop / webui 会直接使用 shared-ui 资源里的 key
// （例如 desktop 的 ChatPanel 写死 t("chat.emptyHint")）。只看本包源码就会
// 把它们判成未使用——#248 曾因此删掉 21 个仍在用的 key，桌面端直接显示
// 原始 key 字符串。这里锁住「跨包源码合并比对」这个语义。

import assert from "node:assert/strict";
import test from "node:test";

import { isDynamicKey, isKeyReferenced } from "./check-i18n-unused.mjs";

test("isKeyReferenced finds a key used by another package", () => {
  // 模拟「shared-ui 资源 + desktop 源码」的组合：key 只出现在 desktop 侧。
  const desktopSource = 'const label = t("chat.emptyHint");';
  assert.equal(isKeyReferenced("chat.emptyHint", desktopSource), true);
});

test("isKeyReferenced accepts lenient last-segment matches", () => {
  // 末段宽松匹配保留：宁可少报真死 key，也不能误删在用的。
  assert.equal(isKeyReferenced("chat.emptyHint", 'aria-label="emptyHint"'), true);
});

test("isKeyReferenced rejects a genuinely unreferenced key", () => {
  const source = 'const label = t("common.save");';
  assert.equal(isKeyReferenced("git.discardFailed", source), false);
});

test("isDynamicKey covers the documented dynamic prefixes", () => {
  // 这两组在运行时由模板字符串拼出，静态扫描必然看不到（见脚本内出处注释）。
  assert.equal(isDynamicKey("settings.daemon.mode_shared"), true);
  assert.equal(isDynamicKey("settings.daemon.mode_in_process_desc"), true);
  assert.equal(isDynamicKey("spec.errors.SPEC_NO_PROVIDER"), true);
  // 不在白名单里的不许被当成动态 key 放过。
  assert.equal(isDynamicKey("chat.emptyHint"), false);
});

test("dynamic keys are always treated as referenced", () => {
  const emptySource = "";
  assert.equal(isKeyReferenced("settings.daemon.mode_shared", emptySource), true);
});
