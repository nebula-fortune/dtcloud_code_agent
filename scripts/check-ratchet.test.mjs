import test from "node:test";
import assert from "node:assert/strict";

import {
  countTodoFixme,
  countUnwrapExpect,
  stripRustTestModules,
} from "./check-ratchet.mjs";

test("stripRustTestModules cuts at top-level cfg(test) module", () => {
  const source = [
    "fn prod() { let x = y.unwrap(); }",
    "",
    "#[cfg(test)]",
    "mod tests {",
    "  #[test]",
    "  fn t() { let x = y.unwrap(); }",
    "}",
  ].join("\n");
  const stripped = stripRustTestModules(source);
  assert.equal(countUnwrapExpect(stripped), 1, "only the prod unwrap counts");
});

test("stripRustTestModules keeps indented cfg(test) attributes (conservative)", () => {
  // 函数上的内联 cfg(test) 不切——切多了会放宽基线；宁可多计。
  const source = [
    "fn prod() { let x = y.unwrap(); }",
    "  #[cfg(test)]",
    "  fn helper() { let x = y.unwrap(); }",
  ].join("\n");
  assert.equal(countUnwrapExpect(stripRustTestModules(source)), 2);
});

test("countUnwrapExpect matches unwrap and expect call forms", () => {
  assert.equal(countUnwrapExpect("a.unwrap(); b.expect(\"x\"); c.unwrap_or(0)"), 2);
  assert.equal(countUnwrapExpect("clean"), 0);
});

test("countTodoFixme is word-bounded and case-sensitive", () => {
  assert.equal(countTodoFixme("// TODO fix\n// FIXME now\n// todos list"), 2);
  assert.equal(countTodoFixme("const TODOS = []"), 0, "TODOS plural must not match");
});
