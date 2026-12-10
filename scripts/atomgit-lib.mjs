/**
 * AtomGit 脚本共享库：常量、凭证解析、REST 请求与主模块判定。
 *
 * `atomgit-release.mjs` / `atomgit-pr.mjs` / `atomgit-manifest.mjs` 此前各自
 * 实现了一套 `parseCredential` / `resolveToken` / `request`，且环境变量名已
 * 漂移（`RELEASE_API_URL` vs `ATOMGIT_API_URL`）。本模块把这三块收敛到
 * 单一来源；各脚本通过 `createApiClient({...})` 声明自己的环境变量前缀，
 * 保持原有覆盖语义不变。
 *
 * 凭证只从 `ATOMGIT_TOKEN` 或 `git credential fill` 读取，永不写日志/落盘。
 */

import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";

/** AtomGit REST API 基地址。 */
export const DEFAULT_API_BASE = "https://api.atomgit.com/api/v5";

/** 默认仓库空间（企业/个人 path）。 */
export const DEFAULT_OWNER = "zyfsz";

/** 默认仓库名。 */
export const DEFAULT_REPO = "dtcloud_code_agent";

/**
 * 解析 `git credential fill` 的输出（`key=value` 每行一条）。
 *
 * @param {string} text
 * @returns {Record<string, string>}
 */
export function parseCredential(text) {
  return Object.fromEntries(
    text
      .trim()
      .split("\n")
      .filter(Boolean)
      .map((line) => {
        const separator = line.indexOf("=");
        if (separator < 1) {
          throw new Error("invalid git credential response");
        }
        return [line.slice(0, separator), line.slice(separator + 1)];
      }),
  );
}

/**
 * 取 AtomGit 访问令牌：优先 `ATOMGIT_TOKEN`，否则问 `git credential fill`。
 *
 * @returns {string}
 */
export function resolveToken() {
  const configured = process.env.ATOMGIT_TOKEN?.trim();
  if (configured) return configured;

  const response = execFileSync("git", ["credential", "fill"], {
    input: "protocol=https\nhost=atomgit.com\n\n",
    encoding: "utf8",
    stdio: ["pipe", "pipe", "pipe"],
  });
  const token = parseCredential(response).password?.trim();
  if (!token) {
    throw new Error(
      "AtomGit token unavailable; set ATOMGIT_TOKEN or configure git credentials",
    );
  }
  return token;
}

/**
 * 构造绑定到某组环境变量的请求函数。
 *
 * 每个脚本的环境变量覆盖语义不同（release 用 `RELEASE_*`、pr 用
 * `ATOMGIT_*`），通过参数声明，避免统一命名破坏既有工作流。
 *
 * @param {{ apiUrlEnv: string, ownerEnv: string, repoEnv: string }} envNames
 * @returns {(
 *   path: string,
 *   opts?: { method?: string, body?: unknown, form?: FormData },
 * ) => Promise<any>}
 */
export function createApiClient({ apiUrlEnv, ownerEnv, repoEnv }) {
  return async function request(path, { method = "GET", body, form } = {}) {
    const apiBase = process.env[apiUrlEnv]?.trim() || DEFAULT_API_BASE;
    const owner = process.env[ownerEnv]?.trim() || DEFAULT_OWNER;
    const repo = process.env[repoEnv]?.trim() || DEFAULT_REPO;
    const headers = { "private-token": resolveToken() };
    if (body && !form) headers["content-type"] = "application/json";

    const response = await fetch(`${apiBase}/repos/${owner}/${repo}${path}`, {
      method,
      headers,
      body: form ?? (body ? JSON.stringify(body) : undefined),
      // multipart 上传需要 half-duplex 流式发送。
      duplex: form ? "half" : undefined,
    });
    const text = await response.text();
    let payload = {};
    try {
      payload = text ? JSON.parse(text) : {};
    } catch {
      payload = { message: text.slice(0, 500) };
    }
    if (!response.ok) {
      const detail =
        payload.error_message || payload.message || `HTTP ${response.status}`;
      // 状态码必须出现在消息里：release 脚本按 `(404)` 判断「release 尚未创建」
      // 后走创建分支，丢了状态码会退化成硬失败。
      throw new Error(
        `AtomGit API ${method} ${path} failed (${response.status}): ${detail}`,
      );
    }
    return payload;
  };
}

/**
 * 判断模块是否被直接执行（而非被测试 import）。
 *
 * @param {string} moduleUrl `import.meta.url`
 * @param {string | undefined} scriptPath `process.argv[1]`
 * @returns {boolean}
 */
export function isMainModule(moduleUrl, scriptPath) {
  return Boolean(scriptPath) && moduleUrl === pathToFileURL(scriptPath).href;
}
