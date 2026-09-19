// webui 记忆面板薄壳：面板本体在 shared-ui，注入 HTTP 适配层（serve /api/memories*）。
import { MemoriesPanel as SharedMemoriesPanel } from "@dtcloud/shared-ui/components/panels/MemoriesPanel";
import { httpMemoriesTransport } from "../../lib/panelApi";

export function MemoriesPanel({ onDirtyChange }: { onDirtyChange?: (dirty: boolean) => void }) {
  return <SharedMemoriesPanel transport={httpMemoriesTransport} onDirtyChange={onDirtyChange} />;
}
