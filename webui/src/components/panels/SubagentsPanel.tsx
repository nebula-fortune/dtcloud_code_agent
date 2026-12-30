// webui 子代理面板薄壳：面板本体在 shared-ui，注入 HTTP 适配层
// （serve /api/subagents*，session cookie 鉴权；15.3b 切片二）。
import { SubagentsPanel as SharedSubagentsPanel } from "@dtcloud/shared-ui/components/panels/SubagentsPanel";
import { httpSubagentsTransport } from "../../lib/panelApi";

export function SubagentsPanel() {
  return <SharedSubagentsPanel transport={httpSubagentsTransport} />;
}
