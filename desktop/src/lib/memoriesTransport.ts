import type { MemoriesTransport } from "@dtcloud/shared-ui/components/panels/MemoriesPanel";
import { tauriDeleteMemory, tauriListMemories, tauriSetMemory } from "./tauri";

/** shared MemoriesPanel 的 Tauri 传输层（set 语义为新增或覆盖）。 */
export const memoriesTransport: MemoriesTransport = {
  list: () => tauriListMemories(),
  set: (key, value) => tauriSetMemory(key, value),
  delete: (key) => tauriDeleteMemory(key),
};
