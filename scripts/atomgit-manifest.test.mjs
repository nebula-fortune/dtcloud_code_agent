import assert from "node:assert/strict";
import test from "node:test";
import { parseArgs } from "./atomgit-manifest.mjs";

test("parses the update channel command", () => {
  assert.deepEqual(parseArgs(["--version", "v0.7.0"]), {
    version: "v0.7.0", manifest: "artifacts/latest.json", branch: "updates",
    repository: "https://atomgit.com/zyfsz/dtcloud_code_agent.git",
  });
  assert.throws(() => parseArgs(["--version", "0.7.0"]), /v-prefixed/);
  assert.throws(() => parseArgs(["--version", "v0.7.0", "--branch", "../master"]), /invalid/);
  assert.throws(() => parseArgs(["--version", "v0.7.0", "--repository", "http://atomgit.test/repo"]), /HTTPS/);
});
