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

test("stripRustTestModules keeps production code that follows a test module", () => {
  // 回归：旧实现从第一个 cfg(test) 一直切到文件尾，把测试模块**之后**的
  // 生产代码一起排除——计数偏低、基线被自动收紧，真实债务反而被掩盖。
  const source = [
    "fn prod_a() { let x = y.unwrap(); }",
    "#[cfg(test)]",
    "mod tests {",
    "  #[test]",
    "  fn t() { let x = y.unwrap(); }",
    "}",
    "fn prod_b() { let x = y.unwrap(); }",
  ].join("\n");
  assert.equal(
    countUnwrapExpect(stripRustTestModules(source)),
    2,
    "测试模块前后的生产代码都必须计入",
  );
});

test("stripRustTestModules tolerates attributes between cfg(test) and mod", () => {
  const source = [
    "fn prod() {}",
    "#[cfg(test)]",
    "#[allow(clippy::unwrap_used)]",
    "mod tests {",
    "  fn t() { let x = y.unwrap(); }",
    "}",
  ].join("\n");
  assert.equal(countUnwrapExpect(stripRustTestModules(source)), 0);
});

test("stripRustTestModules handles the same-line form", () => {
  const source = [
    "fn prod() {}",
    "#[cfg(test)] mod tests {",
    "  fn t() { let x = y.unwrap(); }",
    "}",
    "fn prod_after() { let x = y.unwrap(); }",
  ].join("\n");
  assert.equal(
    countUnwrapExpect(stripRustTestModules(source)),
    1,
    "同行形态也应被剥离，且不影响其后的生产代码",
  );
});

test("stripRustTestModules ignores braces inside raw strings in test modules", () => {
  // 回归：测试模块里常有 `const SRC: &str = r#"…"#` 这类内嵌代码样例，其中
  // 会出现**顶格 `}`**。早期按「顶格 `}` 单独成行」找边界的实现会被它骗到，
  // 提前收手 → 测试代码留在计数里 → 假失败（真实案例：dtframe/modules.rs）。
  const source = [
    "fn prod() { let x = y.unwrap(); }",
    "#[cfg(test)]",
    "mod tests {",
    '    const SRC: &str = r#"',
    "fn inner() {",
    "}",
    '"#;',
    "    #[test]",
    "    fn t() { let x = y.unwrap(); }",
    "}",
  ].join("\n");
  assert.equal(
    countUnwrapExpect(stripRustTestModules(source)),
    1,
    "原始字符串里的顶格 } 不得被当成测试模块的收尾",
  );
});

test("stripRustTestModules handles nested block comments and escaped quotes", () => {
  const source = [
    "fn prod() {}",
    "#[cfg(test)]",
    "mod tests {",
    "    /* 外层 /* 内层 */ 仍是注释 */",
    '    const Q: &str = "a\\"b{";',
    "    fn t() { let x = y.unwrap(); }",
    "}",
    "fn prod_after() { let x = y.unwrap(); }",
  ].join("\n");
  assert.equal(
    countUnwrapExpect(stripRustTestModules(source)),
    1,
    "注释与转义引号不得干扰模块边界，其后的生产代码必须计入",
  );
});

test("stripRustTestModules is conservative on an unterminated module", () => {
  // 找不到配平的收尾 `}` → 整块保留（多计），绝不猜边界。
  const source = [
    "#[cfg(test)]",
    "mod tests {",
    "  fn t() { let x = y.unwrap(); }",
  ].join("\n");
  assert.equal(countUnwrapExpect(stripRustTestModules(source)), 1);
});

test("stripRustTestModules leaves a non-cfg(test) module untouched", () => {
  const source = [
    "mod prod_mod {",
    "  fn f() { let x = y.unwrap(); }",
    "}",
  ].join("\n");
  assert.equal(countUnwrapExpect(stripRustTestModules(source)), 1);
});

test("countUnwrapExpect matches unwrap and expect call forms", () => {
  assert.equal(countUnwrapExpect("a.unwrap(); b.expect(\"x\"); c.unwrap_or(0)"), 2);
  assert.equal(countUnwrapExpect("clean"), 0);
});

test("countTodoFixme is word-bounded and case-sensitive", () => {
  assert.equal(countTodoFixme("// TODO fix\n// FIXME now\n// todos list"), 2);
  assert.equal(countTodoFixme("const TODOS = []"), 0, "TODOS plural must not match");
});
