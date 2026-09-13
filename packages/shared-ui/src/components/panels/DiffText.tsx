import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";

interface DiffTextProps {
  /** unified diff 全文 */
  text: string;
  /** text 为空时渲染的空态（文案 i18n 留在调用方） */
  empty?: ReactNode;
  /** 附加到 <pre> 的类名（内边距、最大高度、背景由调用方决定） */
  className?: string;
  /** true 时长行折行（Git 面板展开块），false 时横向滚动（Diff 面板主视图） */
  wrap?: boolean;
}

function diffLineClass(line: string): string {
  if (line.startsWith("+")) return "text-success";
  if (line.startsWith("-")) return "text-danger";
  if (line.startsWith("@@")) return "text-primary";
  return "text-content-2";
}

/**
 * unified diff 按行着色渲染（+ 绿 / - 红 / @@ 主题色），Diff 面板与 Git 面板展开块共用。
 * 字号、内边距、最大高度由调用方通过 className 决定。
 */
/** 渲染行数上限（B4）：lockfile 级 diff 全量渲染数千 DOM 节点；
 * 2000 行后截断——视觉上限（max-h）只是裁剪，DOM 仍全量。 */
const MAX_RENDER_LINES = 2000;

export function DiffText({ text, empty, className = "", wrap = false }: DiffTextProps) {
  const { t } = useTranslation();
  if (!text) return <>{empty ?? null}</>;
  const allLines = text.split("\n");
  const truncated = allLines.length > MAX_RENDER_LINES;
  const lines = truncated ? allLines.slice(0, MAX_RENDER_LINES) : allLines;
  return (
    <pre
      className={`overflow-auto ${wrap ? "whitespace-pre-wrap" : "whitespace-pre"} font-mono leading-relaxed text-content-2 ${className}`}
    >
      {lines.map((line, i) => (
        <div key={`${i}:${line.slice(0, 16)}`} className={diffLineClass(line)}>{line || " "}</div>
      ))}
      {truncated && (
        <div className="text-muted italic">
          {t("diff.truncated", { count: allLines.length - MAX_RENDER_LINES })}
        </div>
      )}
    </pre>
  );
}
