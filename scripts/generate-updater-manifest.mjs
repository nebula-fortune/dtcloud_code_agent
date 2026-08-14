#!/usr/bin/env node

import { createHash } from "node:crypto";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { pathToFileURL } from "node:url";

const DEFAULT_DOWNLOAD_BASE = "https://atomgit.com/zyfsz/dtcloud_code_agent/releases/download";

export function parseArgs(args) {
  const options = { artifacts: "artifacts", output: "artifacts/latest.json", notes: "" };
  for (let index = 0; index < args.length; index += 2) {
    const key = args[index];
    const value = args[index + 1];
    if (!["--version", "--artifacts", "--output", "--notes", "--download-base"].includes(key) || !value) {
      throw new Error("usage: generate-updater-manifest.mjs --version <vX.Y.Z> [--artifacts dir] [--output file] [--notes file] [--download-base url]");
    }
    options[key.slice(2).replace("-", "_")] = value;
  }
  if (!/^v?\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(options.version ?? "")) {
    throw new Error("--version must be a semantic version");
  }
  return options;
}

function walk(directory) {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    return entry.isDirectory() ? walk(path) : [path];
  });
}

export function updaterPlatforms(files) {
  const candidates = {};
  for (const signaturePath of files.filter((path) => path.endsWith(".sig")).sort()) {
    const artifactPath = signaturePath.slice(0, -4);
    // 签名必须与实际产物一一对应：孤儿 .sig 意味着上传清单漏了产物，
    // 静默跳过会把不完整的发布推给用户。
    if (!files.includes(artifactPath)) {
      throw new Error(`updater signature without matching artifact: ${basename(signaturePath)}`);
    }
    const name = basename(artifactPath);
    const signature = readFileSync(signaturePath, "utf8").trim();
    if (!signature) {
      throw new Error(`empty updater signature: ${basename(signaturePath)}`);
    }
    let keys = [];
    if (/\.AppImage\.tar\.gz$/i.test(name)) keys = ["linux-x86_64"];
    else if (/\.app\.tar\.gz$/i.test(name)) {
      keys = /universal/i.test(artifactPath) ? ["darwin-x86_64", "darwin-aarch64"]
        : [/aarch64|arm64/i.test(artifactPath) ? "darwin-aarch64" : "darwin-x86_64"];
    } else if (/\.(?:msi|nsis)\.zip$/i.test(name)) keys = ["windows-x86_64"];
    for (const key of keys) {
      (candidates[key] ??= []).push({ name, signature });
    }
  }
  const platforms = {};
  for (const [key, matches] of Object.entries(candidates)) {
    if (key === "windows-x86_64") {
      platforms[key] = selectWindowsArtifact(matches);
    } else {
      if (matches.length > 1) throw new Error(`multiple updater artifacts for ${key}`);
      platforms[key] = matches[0];
    }
  }
  return platforms;
}

// Windows 平台策略（显式）：Tauri 可能同时产出 msi 与 nsis 两种安装器，
// updater 固定优先 nsis（自动更新体验更完整）。没有 nsis 时仅当 msi 恰好
// 一份才退回 msi；其余“多份同平台产物”一律视为发布配置错误，直接报错。
function selectWindowsArtifact(matches) {
  const nsis = matches.filter(({ name }) => /\.nsis\.zip$/i.test(name));
  if (nsis.length > 1) {
    throw new Error(`multiple NSIS updater artifacts for windows-x86_64: ${nsis.map((m) => m.name).join(", ")}`);
  }
  if (nsis.length === 1) return nsis[0];
  if (matches.length > 1) {
    throw new Error(`multiple Windows updater artifacts without NSIS: ${matches.map((m) => m.name).join(", ")}`);
  }
  return matches[0];
}

export function cliPlatforms(files) {
  const patterns = {
    "x86_64-unknown-linux-gnu": /^dtcode-x86_64-unknown-linux-gnu\.tar\.gz$/,
    "x86_64-apple-darwin": /^dtcode-x86_64-apple-darwin\.tar\.gz$/,
    "aarch64-apple-darwin": /^dtcode-aarch64-apple-darwin\.tar\.gz$/,
    "x86_64-pc-windows-msvc": /^dtcode-x86_64-pc-windows-msvc\.zip$/,
  };
  return Object.fromEntries(Object.entries(patterns).map(([target, pattern]) => {
    const matches = files.filter((path) => pattern.test(basename(path)));
    if (matches.length !== 1) throw new Error(`expected one CLI artifact for ${target}, found ${matches.length}`);
    const hash = createHash("sha256").update(readFileSync(matches[0])).digest("hex");
    return [target, { name: basename(matches[0]), sha256: hash }];
  }));
}

export function buildManifest({ version, notes = "", pubDate, downloadBase, tag, platforms, cli }) {
  const required = ["linux-x86_64", "darwin-x86_64", "darwin-aarch64", "windows-x86_64"];
  const missing = required.filter((key) => !platforms[key]);
  if (missing.length > 0) throw new Error(`missing signed Tauri updater artifacts: ${missing.join(", ")}`);
  return {
    version: version.replace(/^v/, ""),
    notes,
    pub_date: pubDate,
    platforms: Object.fromEntries(Object.entries(platforms).map(([key, value]) => [
      key,
      {
        signature: value.signature,
        url: `${downloadBase.replace(/\/$/, "")}/${encodeURIComponent(tag)}/${encodeURIComponent(value.name)}`,
      },
    ])),
    cli: Object.fromEntries(Object.entries(cli).map(([key, value]) => [
      key,
      {
        sha256: value.sha256,
        url: `${downloadBase.replace(/\/$/, "")}/${encodeURIComponent(tag)}/${encodeURIComponent(value.name)}`,
      },
    ])),
  };
}

export function main(args) {
  const options = parseArgs(args);
  const files = walk(options.artifacts);
  const tag = options.version.startsWith("v") ? options.version : `v${options.version}`;
  const manifest = buildManifest({
    version: options.version,
    tag,
    notes: options.notes ? readFileSync(options.notes, "utf8") : "",
    pubDate: process.env.RELEASE_PUB_DATE || new Date().toISOString(),
    downloadBase: options.download_base || process.env.RELEASE_DOWNLOAD_BASE || DEFAULT_DOWNLOAD_BASE,
    platforms: updaterPlatforms(files),
    cli: cliPlatforms(files),
  });
  writeFileSync(options.output, `${JSON.stringify(manifest, null, 2)}\n`);
  console.log(`generated ${options.output} for ${Object.keys(manifest.platforms).join(", ")}`);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  }
}
