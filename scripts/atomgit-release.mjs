#!/usr/bin/env node

import { execFileSync } from "node:child_process";
import { openAsBlob, readdirSync, readFileSync } from "node:fs";
import { basename, join } from "node:path";
import { pathToFileURL } from "node:url";

const DEFAULT_API_BASE = "https://api.atomgit.com/api/v5";
const DEFAULT_OWNER = "zyfsz";
const DEFAULT_REPO = "dtcloud_code_agent";

export function parseArgs(args) {
  const options = { artifacts: "artifacts", notes: "" };
  for (let index = 0; index < args.length; index += 1) {
    const key = args[index];
    const value = args[index + 1];
    if (!["--version", "--artifacts", "--notes", "--target"].includes(key) || !value) {
      throw new Error("usage: atomgit-release.mjs --version <vX.Y.Z> [--artifacts dir] [--notes file] [--target sha]");
    }
    options[key.slice(2)] = value;
    index += 1;
  }
  if (!/^v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(options.version ?? "")) {
    throw new Error("--version must be a v-prefixed semantic version");
  }
  return options;
}

export function parseCredential(text) {
  return Object.fromEntries(text.trim().split("\n").filter(Boolean).map((line) => {
    const separator = line.indexOf("=");
    if (separator < 1) throw new Error("invalid git credential response");
    return [line.slice(0, separator), line.slice(separator + 1)];
  }));
}

function resolveToken() {
  if (process.env.ATOMGIT_TOKEN?.trim()) return process.env.ATOMGIT_TOKEN.trim();
  const response = execFileSync("git", ["credential", "fill"], {
    input: "protocol=https\nhost=atomgit.com\n\n", encoding: "utf8", stdio: ["pipe", "pipe", "pipe"],
  });
  const token = parseCredential(response).password?.trim();
  if (!token) throw new Error("AtomGit token unavailable; set ATOMGIT_TOKEN or configure git credentials");
  return token;
}

async function request(path, { method = "GET", body, form } = {}) {
  const base = process.env.RELEASE_API_URL?.trim() || DEFAULT_API_BASE;
  const owner = process.env.RELEASE_OWNER?.trim() || DEFAULT_OWNER;
  const repo = process.env.RELEASE_REPO?.trim() || DEFAULT_REPO;
  const headers = { "private-token": resolveToken() };
  if (body) headers["content-type"] = "application/json";
  const response = await fetch(`${base}/repos/${owner}/${repo}${path}`, {
    method, headers, body: form ?? (body ? JSON.stringify(body) : undefined), duplex: form ? "half" : undefined,
  });
  const text = await response.text();
  if (!response.ok) throw new Error(`Release API ${method} ${path} failed (${response.status}): ${text.slice(0, 300)}`);
  return text ? JSON.parse(text) : {};
}

async function getOrCreateRelease(options) {
  try {
    return await request(`/releases/tags/${encodeURIComponent(options.version)}`);
  } catch (error) {
    if (!String(error).includes("(404)")) throw error;
  }
  const notes = options.notes ? readFileSync(options.notes, "utf8") : "";
  return request("/releases", { method: "POST", body: {
    tag_name: options.version,
    name: `DTCloud Code Agent ${options.version}`,
    body: notes,
    target_commitish: options.target || "master",
    prerelease: false,
  } });
}

async function upload(tagName, path) {
  // AtomGit/GitCode 平台 2025-06 后的附件上传流程：先按 tag + file_name 换
  // 预签名 PUT 地址（带 OBS 回调头），PUT 成功后平台经回调自动把附件挂到
  // release——不再有 /releases/{id}/attach_files 直传端点（已 404）。
  const name = basename(path);
  // request() 已内部 JSON.parse 并返回对象（v0.9.0 后重构引入）；此前此处
  // 再包一层 JSON.parse 会把对象强转为 "[object Object]" 而崩溃。
  const info = await request(
    `/releases/${encodeURIComponent(tagName)}/upload_url?file_name=${encodeURIComponent(name)}`,
  );
  if (!info.url) throw new Error(`upload_url response missing url for ${name}`);
  const body = readFileSync(path);
  const response = await fetch(info.url, { method: "PUT", headers: info.headers ?? {}, body });
  if (!response.ok) {
    throw new Error(`upload ${name} failed (${response.status}): ${(await response.text()).slice(0, 200)}`);
  }
  console.log(`uploaded ${name}`);
}

export async function main(args) {
  const options = parseArgs(args);
  const release = await getOrCreateRelease(options);
  // 平台 release 对象没有数字 id，附件上传与去重都按 tag/name 进行。
  const existing = new Set((release.assets ?? []).map((asset) => asset.name));
  const paths = readdirSync(options.artifacts, { withFileTypes: true })
    .filter((entry) => entry.isFile()).map((entry) => join(options.artifacts, entry.name)).sort();
  if (paths.length === 0) throw new Error(`no release artifacts found in ${options.artifacts}`);
  for (const path of paths) {
    const name = basename(path);
    if (existing.has(name)) {
      console.log(`skipped existing ${name}`);
    } else {
      await upload(options.version, path);
    }
  }
  console.log(`published ${options.version}`);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  });
}
