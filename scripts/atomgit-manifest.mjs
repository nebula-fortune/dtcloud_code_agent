#!/usr/bin/env node

import { execFileSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DEFAULT_OWNER, DEFAULT_REPO, isMainModule } from "./atomgit-lib.mjs";

// 默认仓库地址由共享库的 owner/repo 常量拼出，避免第四处重复硬编码。
const DEFAULT_REPOSITORY = `https://atomgit.com/${DEFAULT_OWNER}/${DEFAULT_REPO}.git`;

export function parseArgs(args) {
  const options = { manifest: "artifacts/latest.json", branch: "updates", repository: DEFAULT_REPOSITORY };
  for (let index = 0; index < args.length; index += 2) {
    const key = args[index];
    const value = args[index + 1];
    if (!["--manifest", "--branch", "--version", "--repository"].includes(key) || !value) {
      throw new Error("usage: atomgit-manifest.mjs --version <vX.Y.Z> [--manifest file] [--branch updates] [--repository url]");
    }
    options[key.slice(2)] = value;
  }
  if (!/^v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(options.version ?? "")) {
    throw new Error("--version must be a v-prefixed semantic version");
  }
  if (!/^[0-9A-Za-z._/-]+$/.test(options.branch) || options.branch.includes("..")) {
    throw new Error("--branch is invalid");
  }
  if (!options.repository.startsWith("https://")) throw new Error("--repository must use HTTPS");
  return options;
}

function git(args, options = {}) {
  return execFileSync("git", args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], ...options });
}

function createAskpass(directory) {
  const path = join(directory, "atomgit-askpass.sh");
  writeFileSync(path, `#!/bin/sh
case "$1" in
  *Username*) printf '%s\\n' "$ATOMGIT_USERNAME" ;;
  *) printf '%s\\n' "$ATOMGIT_TOKEN" ;;
esac
`);
  chmodSync(path, 0o700);
  return path;
}

export async function main(args) {
  const options = parseArgs(args);
  JSON.parse(readFileSync(options.manifest, "utf8"));
  const token = process.env.ATOMGIT_TOKEN?.trim();
  const username = process.env.ATOMGIT_USERNAME?.trim();
  if (!token || !username) throw new Error("ATOMGIT_USERNAME and ATOMGIT_TOKEN are required");

  const temporary = mkdtempSync(join(tmpdir(), "dtcloud-update-channel-"));
  try {
    const askpass = createAskpass(temporary);
    const environment = {
      ...process.env,
      ATOMGIT_TOKEN: token,
      ATOMGIT_USERNAME: username,
      GIT_ASKPASS: askpass,
      GIT_TERMINAL_PROMPT: "0",
    };
    const checkout = join(temporary, "checkout");
    git(["clone", "--depth", "1", "--single-branch", "--branch", options.branch, options.repository, checkout], { env: environment });
    copyFileSync(options.manifest, join(checkout, "latest.json"));
    git(["-C", checkout, "add", "latest.json"], { env: environment });
    if (!git(["-C", checkout, "status", "--porcelain", "--", "latest.json"], { env: environment }).trim()) {
      console.log(`latest.json on ${options.branch} already describes ${options.version}`);
      return;
    }
    git(["-C", checkout, "-c", "user.name=DTCloud Release Bot", "-c", "user.email=release-bot@dtcloud.local", "commit", "-m", `chore(release): publish update manifest for ${options.version}`], { env: environment });
    git(["-C", checkout, "push", "origin", `HEAD:${options.branch}`], { env: environment });
    console.log(`published latest.json to ${options.branch} for ${options.version}`);
  } finally {
    rmSync(temporary, { recursive: true, force: true });
  }
}

if (isMainModule(import.meta.url, process.argv[1])) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  });
}
