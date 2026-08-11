import { renderMarkdown as renderSharedMarkdown } from "@dtcloud/shared-ui/lib/markdown";
import i18n from "../i18n";

export function renderMarkdown(raw: string): string {
  return renderSharedMarkdown(raw, {
    codeCopy: {
      ariaLabel: i18n.t("markdown.copyCode"),
      label: i18n.t("markdown.copy"),
    },
  });
}
