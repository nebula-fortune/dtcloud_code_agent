import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { buildManifest, cliPlatforms, parseArgs, updaterPlatforms } from "./generate-updater-manifest.mjs";

const cli = {
  "x86_64-unknown-linux-gnu": { name: "dtcode-x86_64-unknown-linux-gnu.tar.gz", sha256: "1".repeat(64) },
  "x86_64-apple-darwin": { name: "dtcode-x86_64-apple-darwin.tar.gz", sha256: "2".repeat(64) },
  "aarch64-apple-darwin": { name: "dtcode-aarch64-apple-darwin.tar.gz", sha256: "3".repeat(64) },
  "x86_64-pc-windows-msvc": { name: "dtcode-x86_64-pc-windows-msvc.zip", sha256: "4".repeat(64) },
};

test("maps signed Tauri artifacts to updater platform keys", () => {
  const root = mkdtempSync(join(tmpdir(), "dtcloud-updater-"));
  const nested = join(root, "desktop-universal-apple-darwin", "bundle");
  mkdirSync(join(root, "desktop-universal-apple-darwin"));
  mkdirSync(nested);
  const artifacts = [
    "DTCloud_0.7.0_amd64.AppImage.tar.gz",
    "DTCloud_0.7.0.app.tar.gz",
    "DTCloud_0.7.0_x64_en-US.msi.zip",
  ];
  const files = [];
  for (const artifact of artifacts) {
    const path = join(nested, artifact);
    writeFileSync(path, "bundle");
    writeFileSync(`${path}.sig`, `signature-${artifact}`);
    files.push(path, `${path}.sig`);
  }
  assert.deepEqual(Object.keys(updaterPlatforms(files)).sort(), [
    "darwin-aarch64", "darwin-x86_64", "linux-x86_64", "windows-x86_64",
  ]);
});

test("prefers NSIS when Tauri emits both Windows installer formats", () => {
  const root = mkdtempSync(join(tmpdir(), "dtcloud-windows-updater-"));
  const files = [];
  for (const name of ["DTCloud_0.7.0_x64_en-US.msi.zip", "DTCloud_0.7.0_x64-setup.nsis.zip"]) {
    const path = join(root, name);
    writeFileSync(path, "bundle");
    writeFileSync(`${path}.sig`, `signature-${name}`);
    files.push(path, `${path}.sig`);
  }
  assert.match(updaterPlatforms(files)["windows-x86_64"].name, /\.nsis\.zip$/);
});

test("rejects a signature file without its artifact", () => {
  const root = mkdtempSync(join(tmpdir(), "dtcloud-orphan-sig-"));
  const orphan = join(root, "DTCloud_0.7.0_amd64.AppImage.tar.gz.sig");
  writeFileSync(orphan, "signature-without-artifact");
  assert.throws(() => updaterPlatforms([orphan]), /without matching artifact/);
});

test("rejects an empty signature file", () => {
  const root = mkdtempSync(join(tmpdir(), "dtcloud-empty-sig-"));
  const artifact = join(root, "DTCloud_0.7.0_amd64.AppImage.tar.gz");
  writeFileSync(artifact, "bundle");
  writeFileSync(`${artifact}.sig`, "   \n");
  assert.throws(() => updaterPlatforms([artifact, `${artifact}.sig`]), /empty updater signature/);
});

test("rejects duplicate NSIS artifacts instead of silently picking one", () => {
  const root = mkdtempSync(join(tmpdir(), "dtcloud-dup-nsis-"));
  const files = [];
  for (const name of ["DTCloud_0.7.0_x64-setup.nsis.zip", "DTCloud_0.7.0_x64-setup-2.nsis.zip"]) {
    const path = join(root, name);
    writeFileSync(path, "bundle");
    writeFileSync(`${path}.sig`, `signature-${name}`);
    files.push(path, `${path}.sig`);
  }
  assert.throws(() => updaterPlatforms(files), /multiple NSIS updater artifacts/);
});

test("rejects multiple MSI artifacts when no NSIS build exists", () => {
  const root = mkdtempSync(join(tmpdir(), "dtcloud-dup-msi-"));
  const files = [];
  for (const name of ["DTCloud_0.7.0_x64_en-US.msi.zip", "DTCloud_0.7.0_x64_zh-CN.msi.zip"]) {
    const path = join(root, name);
    writeFileSync(path, "bundle");
    writeFileSync(`${path}.sig`, `signature-${name}`);
    files.push(path, `${path}.sig`);
  }
  assert.throws(() => updaterPlatforms(files), /multiple Windows updater artifacts without NSIS/);
});

test("builds release download URLs and strips the version prefix", () => {
  const manifest = buildManifest({
    version: "v0.7.0",
    notes: "notes",
    pubDate: "2026-08-13T00:00:00.000Z",
    downloadBase: "https://atomgit.example/releases/download/",
    tag: "v0.7.0",
    platforms: {
      "linux-x86_64": { name: "linux.tar.gz", signature: "signed" },
      "darwin-x86_64": { name: "mac.tar.gz", signature: "signed" },
      "darwin-aarch64": { name: "mac.tar.gz", signature: "signed" },
      "windows-x86_64": { name: "windows.zip", signature: "signed" },
    },
    cli,
  });
  assert.equal(manifest.version, "0.7.0");
  assert.equal(manifest.platforms["linux-x86_64"].url, "https://atomgit.example/releases/download/v0.7.0/linux.tar.gz");
  assert.equal(manifest.cli["x86_64-pc-windows-msvc"].sha256, "4".repeat(64));
});

test("hashes exactly one CLI archive for every supported target", () => {
  const root = mkdtempSync(join(tmpdir(), "dtcloud-cli-updater-"));
  const files = Object.values(cli).map(({ name }, index) => {
    const path = join(root, name);
    writeFileSync(path, `archive-${index}`);
    return path;
  });
  const platforms = cliPlatforms(files);
  assert.deepEqual(Object.keys(platforms).sort(), Object.keys(cli).sort());
  assert.match(platforms["x86_64-unknown-linux-gnu"].sha256, /^[a-f0-9]{64}$/);
});

test("refuses to publish a partial Desktop update", () => {
  assert.throws(() => buildManifest({
    version: "v0.7.0", pubDate: "2026-08-13T00:00:00.000Z", downloadBase: "https://example.test",
    tag: "v0.7.0", platforms: { "linux-x86_64": { name: "app", signature: "signed" } }, cli,
  }), /darwin-x86_64.*windows-x86_64/);
});

test("rejects missing and invalid release versions", () => {
  assert.throws(() => parseArgs([]), /semantic version/);
  assert.throws(() => parseArgs(["--version", "next"]), /semantic version/);
});
