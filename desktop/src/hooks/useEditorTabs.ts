import { useCallback, useEffect, useRef, useState, type MutableRefObject } from "react";
import { useTranslation } from "react-i18next";
import { tauriReadFile, tauriWriteFile } from "../lib/tauri";
import { formatError, getLanguage } from "../lib/utils";
import { pathBasename } from "../lib/path";
import { useToast } from "../components/common/useToast";
import type { UnsavedChangesResult } from "../components/common/UnsavedChangesDialog";
import type { CodeEditorHandle } from "../components/editor/CodeEditor";
import type { EditorTab, SidebarPanel } from "../types";

const SAVE_ERR_MSG_KEY = "app.saveFailed";

interface UseEditorTabsOptions {
  compactLayout: boolean;
  /** 窄屏下打开文件后收起侧栏（overlay 模式避免遮挡编辑器）。 */
  setActiveSidebar: (panel: SidebarPanel | null) => void;
  /** CodeEditor 实例句柄：保存时从这里取 Monaco model 的实时内容。 */
  codeEditorRef: MutableRefObject<CodeEditorHandle | null>;
}

/**
 * 编辑器 tab 生命周期：打开/切换/关闭（含未保存确认）、dirty 标记、保存。
 * 状态集中在 hook 内；App 只消费渲染所需的最小接口。
 */
export function useEditorTabs({ compactLayout, setActiveSidebar, codeEditorRef }: UseEditorTabsOptions) {
  const { t } = useTranslation();
  const { toast } = useToast();
  const [tabs, setTabs] = useState<EditorTab[]>([]);
  const [activeTabPath, setActiveTabPath] = useState<string | null>(null);
  const [revealPosition, setRevealPosition] = useState<{ path: string; line: number; column: number } | null>(null);
  // 未保存确认携带文件路径 payload，属于编辑器关闭流程，不进 shell modal
  const [pendingClosePath, setPendingClosePath] = useState<string | null>(null);
  const [savingBeforeClose, setSavingBeforeClose] = useState(false);

  // tabs 镜像：让依赖 tabs 的回调保持稳定引用（不在依赖里写 tabs）
  const tabsRef = useRef<EditorTab[]>([]);
  useEffect(() => { tabsRef.current = tabs; }, [tabs]);
  // activeTabPath 镜像：键盘快捷键、close 时读取最新值
  const activeTabPathRef = useRef<string | null>(null);
  useEffect(() => { activeTabPathRef.current = activeTabPath; }, [activeTabPath]);

  const handleFileOpen = useCallback(async (path: string, name: string, content: string) => {
    setTabs((prev) => {
      if (prev.find((tab) => tab.path === path)) return prev;
      return [...prev, { path, name, content, dirty: false, language: getLanguage(path) }];
    });
    setActiveTabPath(path);
    if (compactLayout) setActiveSidebar(null);
  }, [compactLayout, setActiveSidebar]);

  // 注意：依赖里不写 tabs —— 通过 tabsRef 读取最新值，避免每次按键让此回调重建。
  const handleFileSelect = useCallback(async (path: string) => {
    const existing = tabsRef.current.find((tab) => tab.path === path);
    if (existing) {
      setActiveTabPath(path);
      return;
    }
    try {
      const content = await tauriReadFile(path);
      const name = pathBasename(path);
      await handleFileOpen(path, name, content);
    } catch (e) {
      // 文件读失败给用户反馈，避免"点了没反应"
      toast(t("app.openFileFailed", { error: formatError(e, t("error.operationFailed")) }), "error");
    }
  }, [handleFileOpen, toast, t]);

  const handleSearchFileOpen = useCallback(async (path: string, line: number, column: number) => {
    await handleFileSelect(path);
    setRevealPosition({ path, line, column });
    if (compactLayout) setActiveSidebar(null);
  }, [compactLayout, handleFileSelect, setActiveSidebar]);

  const closeTabImmediately = useCallback((path: string) => {
    // 关闭的是当前活动 tab：先基于 tabsRef 算出下一个 active，再 setTabs。
    // 不在 setTabs 回调里调 setActiveTabPath（setState 回调里调别的 setState 是反模式）。
    if (activeTabPathRef.current === path) {
      const remaining = tabsRef.current.filter((tab) => tab.path !== path);
      const last = remaining[remaining.length - 1];
      setActiveTabPath(last ? last.path : null);
    }
    setTabs((prev) => prev.filter((tab) => tab.path !== path));
  }, []);

  const handleTabClose = useCallback((path: string) => {
    const tab = tabsRef.current.find((item) => item.path === path);
    if (tab?.dirty) {
      setPendingClosePath(path);
      return;
    }
    closeTabImmediately(path);
  }, [closeTabImmediately]);

  /** Ctrl+W：关闭当前活动 tab（无活动 tab 时 no-op）。 */
  const closeActiveTab = useCallback(() => {
    if (activeTabPathRef.current) handleTabClose(activeTabPathRef.current);
  }, [handleTabClose]);

  const handleUnsavedResult = useCallback(async (result: UnsavedChangesResult) => {
    const path = pendingClosePath;
    if (!path || savingBeforeClose) return;
    if (result === "cancel") {
      setPendingClosePath(null);
      return;
    }
    if (result === "discard") {
      setPendingClosePath(null);
      closeTabImmediately(path);
      return;
    }

    const tab = tabsRef.current.find((item) => item.path === path);
    if (!tab) {
      setPendingClosePath(null);
      return;
    }
    setSavingBeforeClose(true);
    try {
      const content = codeEditorRef.current?.getContent(path) ?? tab.content;
      await tauriWriteFile(path, content);
      setPendingClosePath(null);
      closeTabImmediately(path);
      toast(t("app.fileSaved"), "success");
    } catch (error) {
      toast(formatError(error, t(SAVE_ERR_MSG_KEY)), "error");
    } finally {
      setSavingBeforeClose(false);
    }
  }, [closeTabImmediately, codeEditorRef, pendingClosePath, savingBeforeClose, t, toast]);

  // 内容变化只标 dirty：编辑中的内容以 Monaco model 为准（见 CodeEditor），
  // 不再每次按键把整个文件字符串拷进 React state 触发全 App 重渲染。
  const handleDirty = useCallback((path: string) => {
    setTabs((prev) =>
      prev.map((tab) => (tab.path === path && !tab.dirty ? { ...tab, dirty: true } : tab))
    );
  }, []);

  const handleSave = useCallback((path: string) => {
    setTabs((prev) => prev.map((tab) => (tab.path === path ? { ...tab, dirty: false } : tab)));
  }, []);

  const handleSaveError = useCallback(() => {
    toast(t(SAVE_ERR_MSG_KEY), "error");
  }, [toast, t]);

  /** 命令面板的"保存文件"：写当前活动 tab。 */
  const saveActiveTab = useCallback(async () => {
    const tab = tabsRef.current.find((item) => item.path === activeTabPathRef.current);
    if (!tab) return;
    try {
      // 实时内容在 Monaco model 里；编辑器未挂载（不应发生）时回退 tab 快照。
      const content = codeEditorRef.current?.getContent(tab.path) ?? tab.content;
      await tauriWriteFile(tab.path, content);
      setTabs((prev) => prev.map((item) => (item.path === tab.path ? { ...item, dirty: false } : item)));
      toast(t("app.fileSaved"), "success");
    } catch (e) {
      // 编辑器自身会继续保留 dirty 状态，避免保存失败后误报已保存。
      toast(formatError(e, t(SAVE_ERR_MSG_KEY)), "error");
    }
  }, [codeEditorRef, toast, t]);

  const handleRevealHandled = useCallback(() => setRevealPosition(null), []);

  return {
    tabs,
    activeTabPath,
    setActiveTabPath,
    revealPosition,
    handleRevealHandled,
    pendingClosePath,
    savingBeforeClose,
    pendingCloseFileName: pendingClosePath
      ? tabsRef.current.find((tab) => tab.path === pendingClosePath)?.name ?? pendingClosePath
      : null,
    handleFileOpen,
    handleFileSelect,
    handleSearchFileOpen,
    handleTabClose,
    closeActiveTab,
    handleUnsavedResult,
    handleDirty,
    handleSave,
    handleSaveError,
    saveActiveTab,
  };
}
