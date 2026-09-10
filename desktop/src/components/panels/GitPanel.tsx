// 面板本体已上移 shared-ui（webui 注入 HTTP 端点同构复用），
// 这里只保留 Tauri 命令适配层与端差异（push/pull 仅 desktop 提供）。
import {
  GitPanel as SharedGitPanel,
  type GitTransport,
} from "@dtcloud/shared-ui/components/panels/GitPanel";
import {
  tauriGitInfo, tauriGitCommit, tauriGitStatus, tauriGitStage, tauriGitDiscard,
  tauriGitPush, tauriGitPull, tauriGitUnstage, tauriGitDiff,
} from "../../lib/tauri";

const transport: GitTransport = {
  info: tauriGitInfo,
  status: tauriGitStatus,
  diff: tauriGitDiff,
  stage: tauriGitStage,
  unstage: tauriGitUnstage,
  discard: tauriGitDiscard,
  commit: tauriGitCommit,
  push: tauriGitPush,
  pull: tauriGitPull,
};

export function GitPanel() {
  return <SharedGitPanel transport={transport} />;
}
