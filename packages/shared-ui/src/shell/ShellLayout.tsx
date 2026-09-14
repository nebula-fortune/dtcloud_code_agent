import { useRef, type ReactNode, type RefObject } from "react";
import { useInert } from "../hooks/useInert";

export interface ShellLayoutProps {
  titleBar?: ReactNode;
  /** null/undefined = 隐藏（对应 sidebarMode === "hidden"）。 */
  activityBar?: ReactNode;
  /** null/undefined = 隐藏（对应非 full 模式）。 */
  sidebar?: ReactNode;
  /** 移动端 backdrop，仅在 sidebar 显示时渲染。 */
  sidebarBackdrop?: ReactNode;
  main: ReactNode;
  bottomPanel?: ReactNode;
  statusBar?: ReactNode;
  /** 模态层，挂在最外层。 */
  overlays?: ReactNode;
  /** 模态打开时把主行容器（activityBar/sidebar/main）整体 inert：
   *  背景不可聚焦/读屏跳过，与 overlay 的焦点陷阱配合。titleBar 保持
   *  可交互（模态自身的关闭途径不锁死）。 */
  contentInert?: boolean;
  /** contentInert 的替代：调用方自持容器 ref（与 contentInert 二选一）。 */
  contentRef?: RefObject<HTMLDivElement | null>;
}

/**
 * 通用布局骨架，DOM 结构与 class 名对齐 webui App.tsx 现状，
 * 两端现有样式表（bg-base / border-border-1 等 token class）继续生效。
 */
export function ShellLayout({
  titleBar,
  activityBar,
  sidebar,
  sidebarBackdrop,
  main,
  bottomPanel,
  statusBar,
  overlays,
  contentInert = false,
  contentRef,
}: ShellLayoutProps) {
  const localRef = useRef<HTMLDivElement>(null);
  // useInert 接 HTMLElement 宽类型；div ref 用原始 RefObject（React 18 的
  // useRef<HTMLDivElement>(null) 返回 RefObject<HTMLDivElement>，与 |null
  // 联合类型不兼容，故这里收窄一次）
  const inertRef = contentRef ?? localRef;
  useInert(inertRef, contentInert);
  return (
    <div className="flex flex-col h-full bg-base">
      {titleBar}
      <div ref={inertRef as RefObject<HTMLDivElement>} className="flex flex-1 min-h-0">
        {activityBar}
        {sidebar != null && (
          <>
            {sidebarBackdrop}
            {sidebar}
          </>
        )}
        <main className="flex flex-1 min-w-0 min-h-0 flex-col">
          <div className="flex-1 min-h-0 flex">{main}</div>
          {bottomPanel}
        </main>
      </div>
      {statusBar}
      {overlays}
    </div>
  );
}
