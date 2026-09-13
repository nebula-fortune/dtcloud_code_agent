import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";
import { useToast } from "@dtcloud/shared-ui/components/Toast";
import type { ShellActions } from "@dtcloud/shared-ui/shell/shellState";
import type { ChangeView } from "@dtcloud/shared-ui/components/chat/ChatPanel";
import type { SidebarPanel } from "../types";
import type { AppModal, BottomTab } from "./useAppShell";

interface Options {
  actions: ShellActions<SidebarPanel, BottomTab, AppModal>;
  startNew: () => Promise<boolean>;
  setSession: (id: string) => void;
}

/**
 * App 壳业务动作：draftRequest/sessionRefreshKey/changeViewFiles 三个本地状态
 * + 会话/面板/底部 tab 的切换语义。壳状态本身在 useAppShell（reducer）。
 */
export function useAppShellActions({ actions, startNew, setSession }: Options) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [sessionRefreshKey, setSessionRefreshKey] = useState(0);
  const [draftRequest, setDraftRequest] = useState<{ id: number; text: string } | null>(null);
  // 聊天"查看变更/代码审查"入口传入的本轮文件；手动打开底部面板时清空
  //（手动入口 = 全工作区视角）
  const [changeViewFiles, setChangeViewFiles] = useState<string[]>([]);

  // 窄屏操作后自动收起侧栏（full → compact），宽屏不动。
  const collapseOnMobile = useCallback(() => {
    if (window.matchMedia("(max-width: 768px)").matches) actions.collapseSidebar();
  }, [actions]);

  const insertFileContext = (path: string) => {
    setDraftRequest({ id: Date.now(), text: t("app.fileContext", { path }) });
    collapseOnMobile();
  };

  const selectSession = (id: string) => {
    setSession(id);
    collapseOnMobile();
  };

  // 聊天 turn 摘要里的"查看变更/代码审查/提交记录"入口：
  // git 落侧栏 Git 面板；diff/review 落底部面板并带本轮文件 scope。
  const handleOpenChangeView = useCallback(
    (view: ChangeView, files: string[]) => {
      if (view === "git") {
        actions.openPanel("git");
        return;
      }
      setChangeViewFiles(files);
      actions.openBottomTab(view);
    },
    [actions],
  );

  // 底栏手动选 tab：手动打开 diff/review 视为全工作区视角，清掉上一轮 scope；
  // 再次点击已激活 tab 收起面板。
  const handleBottomSelect = useCallback(
    (tab: BottomTab) => {
      setChangeViewFiles([]);
      actions.toggleBottomTab(tab);
    },
    [actions],
  );

  const handleNewSession = useCallback(async () => {
    if (await startNew()) setSessionRefreshKey((k) => k + 1);
  }, [startNew]);

  const handleSessionBranched = useCallback(
    (id: string) => {
      setSession(id);
      setSessionRefreshKey((key) => key + 1);
      toast(t("app.branchCreated"), "success");
    },
    [setSession, t, toast],
  );

  return {
    draftRequest,
    sessionRefreshKey,
    changeViewFiles,
    insertFileContext,
    selectSession,
    handleOpenChangeView,
    handleBottomSelect,
    handleNewSession,
    handleSessionBranched,
  };
}
