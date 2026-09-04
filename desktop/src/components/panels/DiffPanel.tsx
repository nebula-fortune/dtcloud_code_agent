// 面板本体已上移 shared-ui；desktop 保留 Tauri 适配层与本轮变更范围操作
// （接受本轮/撤销本轮，webui 不渲染该组按钮）。
import {
  DiffPanel as SharedDiffPanel,
  type DiffTransport,
} from "@dtcloud/shared-ui/components/panels/DiffPanel";
import { tauriGitDiscard, tauriGitDiff, tauriGitStage, tauriGitStatus } from "../../lib/tauri";

const transport: DiffTransport = {
  status: tauriGitStatus,
  diff: tauriGitDiff,
  stage: tauriGitStage,
  discard: tauriGitDiscard,
};

interface DiffPanelProps {
  preferredPaths?: string[];
}

export function DiffPanel({ preferredPaths = [] }: DiffPanelProps) {
  return <SharedDiffPanel transport={transport} preferredPaths={preferredPaths} enableTurnActions />;
}
