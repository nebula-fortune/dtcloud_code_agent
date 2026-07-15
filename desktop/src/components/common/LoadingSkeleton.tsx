import { Icon } from "./Icons";

interface Props {
  message?: string;
}

export function LoadingSkeleton({ message = "加载中..." }: Props) {
  return (
    <div className="flex items-center justify-center h-full p-8">
      <div className="flex items-center gap-3 text-muted text-sm">
        <Icon name="loading" size={20} className="animate-spin" />
        <span>{message}</span>
      </div>
    </div>
  );
}
