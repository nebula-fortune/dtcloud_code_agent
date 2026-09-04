// 面板本体已上移 shared-ui；desktop 适配层 = Tauri review-event 事件流。
// 先订阅再启动；启动失败时面板负责清理监听并展示错误。
import {
  ReviewPanel as SharedReviewPanel,
  type ReviewTransport,
} from "@dtcloud/shared-ui/components/panels/ReviewPanel";
import { tauriCodeReview, onReviewEvent } from "../../lib/tauri";

const transport: ReviewTransport = {
  start: async (paths, onEvent) => {
    const unlisten = await onReviewEvent(onEvent);
    try {
      await tauriCodeReview(paths);
    } catch (e) {
      unlisten();
      throw e;
    }
    return unlisten;
  },
};

interface ReviewPanelProps {
  paths?: string[];
}

export function ReviewPanel({ paths = [] }: ReviewPanelProps) {
  return <SharedReviewPanel transport={transport} paths={paths} />;
}
