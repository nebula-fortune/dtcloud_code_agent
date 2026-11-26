import assert from "node:assert/strict";
import test from "node:test";

import { isMainModule, parseArgs, parseCredential, summarizePull } from "./atomgit-pr.mjs";

test("parseArgs normalizes option names", () => {
  assert.deepEqual(parseArgs(["merge", "--number", "12", "--merge-method", "squash"]), {
    command: "merge",
    options: { number: "12", merge_method: "squash" },
  });
});

test("parseArgs rejects missing values", () => {
  assert.throws(() => parseArgs(["get", "--number"]), /missing value/);
});

test("parseArgs rejects unknown and duplicate options", () => {
  assert.throws(
    () => parseArgs(["merge", "--number", "12", "--merge-methd", "squash"]),
    /unknown option for merge: --merge-methd/,
  );
  assert.throws(
    () => parseArgs(["get", "--number", "12", "--number", "13"]),
    /duplicate option: --number/,
  );
});

test("parseArgs validates merge methods", () => {
  assert.throws(
    () => parseArgs(["merge", "--number", "12", "--merge-method", "fast-forward"]),
    /invalid --merge-method/,
  );
});

test("parseArgs validates administrator force merge", () => {
  assert.deepEqual(parseArgs(["merge", "--number", "12", "--force", "true"]), {
    command: "merge",
    options: { number: "12", force: "true" },
  });
  assert.throws(
    () => parseArgs(["merge", "--number", "12", "--force", "yes"]),
    /invalid --force/,
  );
});

test("main rejects invalid pull request numbers before making a request", async () => {
  const { main } = await import("./atomgit-pr.mjs");
  await assert.rejects(() => main(["get", "--number", "../releases"]), /invalid --number/);
  await assert.rejects(() => main(["merge", "--number", "0"]), /invalid --number/);
});

test("module can be imported when argv has no script path", () => {
  assert.equal(isMainModule(import.meta.url, undefined), false);
});

test("parseCredential preserves tokens containing equals signs", () => {
  assert.deepEqual(parseCredential("username=user\npassword=token=value\n"), {
    username: "user",
    password: "token=value",
  });
});

test("summarizePull returns only stable non-sensitive fields", () => {
  assert.deepEqual(
    summarizePull({
      number: 7,
      title: "Improve release",
      state: "open",
      head: { ref: "feature" },
      base: { ref: "master" },
      html_url: "https://atomgit.example/pulls/7",
      private_token: "must-not-leak",
    }),
    {
      number: 7,
      title: "Improve release",
      state: "open",
      head: "feature",
      base: "master",
      url: "https://atomgit.example/pulls/7",
      merged: false,
    },
  );
});

test("summarizePull ignores API's empty merged_at on an open MR", () => {
  // AtomGit get 响应对未合并 MR 返回 merged_at:""（空串非 null，实测
  // !188/!189），state 才是权威——否则 PR 查询会谎报已合并。
  assert.equal(
    summarizePull({
      number: 188,
      state: "open",
      merged_at: "",
      head: { ref: "feature" },
      base: { ref: "master" },
      html_url: "https://atomgit.example/pulls/188",
    }).merged,
    false,
  );
  assert.equal(
    summarizePull({ state: "merged", merged_at: "2026-11-26T00:00:00Z" }).merged,
    true,
  );
});
