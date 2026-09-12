import { useEffect, useRef } from "react";

/**
 * 数据面板的统一刷新策略（desktop/webui 共用）：
 *
 * 1. 挂载时加载一次——两端都只在面板激活时挂载面板（切走即卸载），
 *    所以"挂载"等价于"面板激活时重新加载"。注意 keep-alive 面板
 *    （desktop 终端/审查）不满足该假设，它们不使用本钩子；
 * 2. 窗口重新聚焦 / 从最小化恢复可见时再加载一次，覆盖面板保持
 *    打开期间发生的外部变更（git 状态、磁盘文件、配置等）；
 * 3. extraDeps 变化时重新加载（如 DiffPanel 的 preferredPaths 切换变更集）。
 *
 * 窗口恢复时 focus 与 visibilitychange 会接连触发，DEDUPLICATE_MS
 * 内只落地一次，避免同一恢复动作打两次后端。
 *
 * load 经 ref 取最新闭包、不进依赖，避免 load 每次渲染重建导致重复加载。
 * 面板内的手动刷新按钮保留不变，与该钩子互补。
 */
const DEDUPLICATE_MS = 200;
// 空默认值模块级常量（字面量 [] 每渲染新引用，作为 effect deps 会无限重载）。
const EMPTY_DEPS: readonly unknown[] = [];

export function usePanelRefresh(
  load: () => void | Promise<void>,
  extraDeps: readonly unknown[] = EMPTY_DEPS,
) {
  const loadRef = useRef(load);
  useEffect(() => {
    loadRef.current = load;
  });

  useEffect(() => {
    // 挂载加载不占用去重窗口：挂载与紧随其后的 focus 属于不同来源的加载
    let lastLoadAt = 0;
    void loadRef.current();
    const runDeduplicated = () => {
      const now = Date.now();
      if (now - lastLoadAt < DEDUPLICATE_MS) return;
      lastLoadAt = now;
      void loadRef.current();
    };
    const onActive = () => {
      if (document.visibilityState === "visible") runDeduplicated();
    };
    window.addEventListener("focus", onActive);
    document.addEventListener("visibilitychange", onActive);
    return () => {
      window.removeEventListener("focus", onActive);
      document.removeEventListener("visibilitychange", onActive);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- extraDeps 由调用方显式声明；load 走 loadRef，刻意不进依赖
  }, extraDeps);
}
