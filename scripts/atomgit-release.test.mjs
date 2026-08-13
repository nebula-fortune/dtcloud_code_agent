import assert from "node:assert/strict";
import test from "node:test";
import { parseArgs, parseCredential } from "./atomgit-release.mjs";

test("parses a release command", () => {
  assert.deepEqual(parseArgs(["--version", "v0.7.0", "--artifacts", "dist"]), {
    version: "v0.7.0", artifacts: "dist", notes: "",
  });
});

test("requires a versioned immutable release", () => {
  assert.throws(() => parseArgs(["--version", "desktop-update"]), /v-prefixed/);
  assert.throws(() => parseArgs(["--version", "0.7.0"]), /v-prefixed/);
});

test("credential parser preserves equals signs", () => {
  assert.deepEqual(parseCredential("username=user\npassword=token=value\n"), {
    username: "user", password: "token=value",
  });
});
