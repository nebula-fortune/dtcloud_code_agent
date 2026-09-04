// webui Git 面板薄壳：面板本体在 shared-ui，注入 HTTP 适配层。
// push/pull 不提供（网络凭证不宜走 HTTP），对应按钮不渲染。
import { GitPanel as SharedGitPanel } from "@dtcloud/shared-ui/components/panels/GitPanel";
import { httpGitTransport } from "../../lib/panelApi";

export function GitPanel() {
  return <SharedGitPanel transport={httpGitTransport} />;
}
