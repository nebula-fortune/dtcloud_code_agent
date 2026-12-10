#!/usr/bin/env node

import { openAsBlob, readdirSync, readFileSync } from "node:fs";
import { basename, join } from "node:path";
import { isMainModule, createApiClient, parseCredential } from "./atomgit-lib.mjs";

// 凭证解析 / 请求 / 主模块判定统一在 atomgit-lib.mjs；本文件只保留发布
// 特有的参数校验与资产上传流程。
export { isMainModule, parseCredential };

// 发布沿用既有的 RELEASE_* 环境变量覆盖语义。
const request = createApiClient({
  apiUrlEnv: "RELEASE_API_URL",
  ownerEnv: "RELEASE_OWNER",
  repoEnv: "RELEASE_REPO",
});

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

if (isMainModule(import.meta.url, process.argv[1])) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  });
}
