import { useTranslation } from "react-i18next";
import { Icon } from "./Icons";

interface Props {
  message?: string;
}

export function LoadingSkeleton({ message }: Props) {
  const { t } = useTranslation();
  const text = message ?? t("common.loading");
  return (
    <div className="flex items-center justify-center h-full p-8">
      <div className="flex items-center gap-3 text-muted text-sm">
        <Icon name="loading" size={20} className="animate-spin" />
        <span>{text}</span>
      </div>
    </div>
  );
}
