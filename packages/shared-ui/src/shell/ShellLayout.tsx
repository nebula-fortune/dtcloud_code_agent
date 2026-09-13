import type { ReactNode } from "react";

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
}: ShellLayoutProps) {
  return (
    <div className="flex flex-col h-full bg-base">
      {titleBar}
      <div className="flex flex-1 min-h-0">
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
