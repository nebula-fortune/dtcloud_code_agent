// webui automations 面板薄壳：面板本体在 shared-ui，注入 HTTP 适配层
// （daemon --http 面 /daemon/automation*，session cookie 鉴权）。
import { AutomationsPanel as SharedAutomationsPanel } from "@dtcloud/shared-ui/components/panels/AutomationsPanel";
import { httpAutomationsTransport } from "../../lib/panelApi";

export function AutomationsPanel() {
  return <SharedAutomationsPanel transport={httpAutomationsTransport} />;
}
