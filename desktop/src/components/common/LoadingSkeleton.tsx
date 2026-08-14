import { LoadingSkeleton as SharedLoadingSkeleton } from "@dtcloud/shared-ui/components/LoadingSkeleton";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";

export function LoadingSkeleton({ message }: { message?: string }) {
  const { t } = useTranslation();
  return (
    <SharedLoadingSkeleton
      message={message ?? t("common.loading")}
      indicator={<Icon name="loading" size={20} className="animate-spin" />}
    />
  );
}
