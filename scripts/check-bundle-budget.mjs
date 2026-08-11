import { readdir, stat } from "node:fs/promises";
import { join, relative } from "node:path";

const KB = 1024;
const budgets = [
  {
    name: "webui",
    directory: "webui/dist/assets",
    maxChunk: 260 * KB,
    // Marked + DOMPurify live in the lazy chat surface; keep the entry chunk
    // capped separately while accounting for the audited parser payload.
    maxTotal: 380 * KB,
  },
  {
    name: "desktop",
    directory: "desktop/dist/assets",
    maxChunk: 700 * KB,
    maxTotal: 3_800 * KB,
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
}

if (failed) {
  console.error("Bundle budget exceeded. Split or defer the added code before increasing a budget.");
  process.exitCode = 1;
}
