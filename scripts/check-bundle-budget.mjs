import { readdir, stat } from "node:fs/promises";
import { basename, join, relative } from "node:path";

const KB = 1024;
const budgets = [
  {
    name: "webui",
    directory: "webui/dist/assets",
    maxChunk: 260 * KB,
    // Marked + DOMPurify live in the lazy chat surface; keep the entry chunk
    // capped separately while accounting for the audited parser payload.
    maxTotal: 380 * KB,
    chunks: [
      { label: "entry", match: /^index-.*\.js$/, max: 250 * KB },
      { label: "chat", match: /^ChatPanel-.*\.js$/, max: 45 * KB },
      { label: "markdown", match: /^markdown-runtime-.*\.js$/, max: 80 * KB },
    ],
  },
  {
    name: "desktop",
    directory: "desktop/dist/assets",
    maxChunk: 700 * KB,
    maxTotal: 3_800 * KB,
    chunks: [
      { label: "entry", match: /^index-.*\.js$/, max: 205 * KB },
      { label: "vendor", match: /^vendor-.*\.js$/, max: 150 * KB },
      { label: "markdown", match: /^markdown-runtime-.*\.js$/, max: 80 * KB },
      { label: "terminal", match: /^xterm-.*\.js$/, max: 300 * KB },
      { label: "monaco runtime", match: /^monaco-(?:base|common|browser|platform)-.*\.js$/, max: 700 * KB },
      { label: "monaco worker", match: /^(?:editor|json)\.worker-.*\.js$/, max: 360 * KB },
    ],
  },
];

async function javascriptFiles(directory) {
  const entries = await readdir(directory, { withFileTypes: true });
  const files = [];
  for (const entry of entries) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) files.push(...await javascriptFiles(path));
    else if (entry.name.endsWith(".js")) files.push(path);
  }
  return files;
}

let failed = false;
for (const budget of budgets) {
  const files = await javascriptFiles(budget.directory);
  const sizes = await Promise.all(files.map(async (path) => ({
    path,
    size: (await stat(path)).size,
  })));
  const largest = sizes.reduce((current, item) => item.size > current.size ? item : current, sizes[0]);
  const total = sizes.reduce((sum, item) => sum + item.size, 0);
  const chunkOk = largest.size <= budget.maxChunk;
  const totalOk = total <= budget.maxTotal;
  console.log(
    `${budget.name}: largest ${relative(budget.directory, largest.path)} ${(largest.size / KB).toFixed(1)} KiB / ${budget.maxChunk / KB} KiB; ` +
    `total ${(total / KB).toFixed(1)} KiB / ${budget.maxTotal / KB} KiB`
  );
  if (!chunkOk || !totalOk) failed = true;
  for (const chunkBudget of budget.chunks) {
    const matching = sizes.filter((item) => chunkBudget.match.test(basename(item.path)));
    const largestMatching = matching.reduce(
      (current, item) => !current || item.size > current.size ? item : current,
      undefined,
    );
    if (!largestMatching) {
      console.error(`${budget.name}: required ${chunkBudget.label} chunk is missing`);
      failed = true;
      continue;
    }
    const targetedOk = largestMatching.size <= chunkBudget.max;
    console.log(
      `  ${chunkBudget.label}: ${basename(largestMatching.path)} ${(largestMatching.size / KB).toFixed(1)} KiB / ${chunkBudget.max / KB} KiB`,
    );
    if (!targetedOk) failed = true;
  }
}

if (failed) {
  console.error("Bundle budget exceeded. Split or defer the added code before increasing a budget.");
  process.exitCode = 1;
}
