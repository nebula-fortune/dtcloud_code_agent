import { useTranslation } from "react-i18next";
import { changeLanguage } from "../../i18n";

export interface EditorSettings {
  fontSize: number;
  tabSize: number;
  wordWrap: boolean;
  minimap: boolean;
  language: string;
}

interface Props {
  settings: EditorSettings;
  onChange: (key: keyof EditorSettings, value: unknown) => void;
}

export function SettingsAppearanceSection({ settings, onChange }: Props) {
  const { t } = useTranslation();
  return (
    <div className="space-y-6">
      <section>
        <h3 className="mb-3 text-xs font-semibold uppercase tracking-wide text-muted">{t("settings.editor")}</h3>
        <div className="space-y-2">
          <label className="flex items-center gap-3 text-sm">
            <span className="w-24 text-content-2">{t("settings.fontSize")}</span>
            <input type="number" value={settings.fontSize} onChange={(event) => onChange("fontSize", parseInt(event.target.value) || 14)} className="w-20 rounded border border-border bg-base px-2 py-1 text-sm text-content outline-none focus:border-primary" />
          </label>
          <label className="flex items-center gap-3 text-sm">
            <span className="w-24 text-content-2">{t("settings.tabSize")}</span>
            <input type="number" value={settings.tabSize} onChange={(event) => onChange("tabSize", parseInt(event.target.value) || 4)} className="w-20 rounded border border-border bg-base px-2 py-1 text-sm text-content outline-none focus:border-primary" />
          </label>
          <label className="flex items-center gap-3 text-sm">
            <span className="w-24 text-content-2">{t("settings.wordWrap")}</span>
            <input type="checkbox" checked={settings.wordWrap} onChange={(event) => onChange("wordWrap", event.target.checked)} />
          </label>
          <label className="flex items-center gap-3 text-sm">
            <span className="w-24 text-content-2">{t("settings.minimap")}</span>
            <input type="checkbox" checked={settings.minimap} onChange={(event) => onChange("minimap", event.target.checked)} />
          </label>
        </div>
      </section>
      <section>
        <h3 className="mb-3 text-xs font-semibold uppercase tracking-wide text-muted">{t("settings.interface")}</h3>
        <label className="flex items-center gap-3 text-sm">
          <span className="w-24 text-content-2">{t("settings.language")}</span>
          <select value={settings.language} onChange={(event) => {
            const language = event.target.value as "zh-CN" | "en-US";
            onChange("language", language);
            void changeLanguage(language);
          }} className="rounded border border-border bg-base px-2 py-1 text-sm text-content outline-none focus:border-primary">
            <option value="zh-CN">{t("settings.langZhCN")}</option>
            <option value="en-US">{t("settings.langEnUS")}</option>
          </select>
        </label>
      </section>
    </div>
  );
}
