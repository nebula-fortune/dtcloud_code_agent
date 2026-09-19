// webui 规则面板薄壳：面板本体在 shared-ui，注入 HTTP 适配层（serve /api/rules*）。
import { RulesPanel as SharedRulesPanel } from "@dtcloud/shared-ui/components/panels/RulesPanel";
import { httpRulesTransport } from "../../lib/panelApi";

export function RulesPanel({ onDirtyChange }: { onDirtyChange?: (dirty: boolean) => void }) {
  return <SharedRulesPanel transport={httpRulesTransport} onDirtyChange={onDirtyChange} />;
}
