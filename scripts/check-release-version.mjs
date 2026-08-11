import { readdirSync, readFileSync } from "node:fs";

const rootPackage = readJson("package.json");
const requested = process.argv[2] ?? rootPackage.version;
const expected = requested.startsWith("v") ? requested.slice(1) : requested;

if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(expected)) {
  fail(`invalid release version: ${requested}`);
}

const observed = new Map([
  ["package.json", rootPackage.version],
  ["package-lock.json (root)", readJson("package-lock.json").packages[""].version],
  ["webui/package.json", readJson("webui/package.json").version],
  ["package-lock.json (webui)", readJson("package-lock.json").packages.webui.version],
  ["desktop/package.json", readJson("desktop/package.json").version],
  ["package-lock.json (desktop)", readJson("package-lock.json").packages.desktop.version],
  ["desktop/src-tauri/tauri.conf.json", readJson("desktop/src-tauri/tauri.conf.json").version],
  ["Cargo.toml [workspace.package]", sectionVersion("Cargo.toml", "workspace.package")],
  ["desktop/src-tauri/Cargo.toml [package]", sectionVersion("desktop/src-tauri/Cargo.toml", "package")],
]);

for (const entry of readdirSync("crates", { withFileTypes: true })) {
  if (!entry.isDirectory()) continue;
  const path = `crates/${entry.name}/Cargo.toml`;
  const manifest = readFileSync(path, "utf8");
  const name = sectionValue(manifest, "package", "name");
  if (name?.startsWith("dtcloud-code-") && !/^version\.workspace\s*=\s*true\s*$/m.test(manifest)) {
    fail(`${path}: internal crates must inherit version.workspace = true`);
  }
}

const mismatches = [...observed].filter(([, version]) => version !== expected);
if (mismatches.length > 0) {
  for (const [source, version] of mismatches) {
    console.error(`${source}: expected ${expected}, found ${String(version)}`);
  }
  process.exit(1);
}

console.log(`release version ${expected} is consistent across ${observed.size} manifests`);

function readJson(path) {
  return JSON.parse(readFileSync(path, "utf8"));
}

function sectionVersion(path, section) {
  const value = sectionValue(readFileSync(path, "utf8"), section, "version");
  if (!value) fail(`${path}: missing version in [${section}]`);
  return value;
}

function sectionValue(manifest, section, key) {
  const header = `[${section}]`;
  const start = manifest.indexOf(header);
  if (start < 0) return undefined;
  const body = manifest.slice(start + header.length);
  const nextSection = body.search(/^\s*\[/m);
  const sectionBody = nextSection < 0 ? body : body.slice(0, nextSection);
  return sectionBody.match(new RegExp(`^${key}\\s*=\\s*"([^"]+)"`, "m"))?.[1];
}

function fail(message) {
  console.error(message);
  process.exit(1);
}
