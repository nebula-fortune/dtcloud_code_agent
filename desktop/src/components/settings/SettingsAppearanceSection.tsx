import { useTranslation } from "react-i18next";
import { SettingsRow } from "@dtcloud/shared-ui/components/settings/SettingsRow";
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

const numberInputClass =
  "w-24 rounded-md border border-border-1 bg-base px-3 py-1.5 text-sm text-content-1 outline-none transition-colors focus:border-primary";

const toggleClass = "h-4 w-4 accent-[var(--color-primary)]";

/** 外观设置：宽版行布局（label 左、控件右），适配设置中心模态。 */
export function SettingsAppearanceSection({ settings, onChange }: Props) {
  const { t } = useTranslation();
  return (
    <div className="space-y-8">
      <section>
        <h3 className="mb-2 text-xs font-semibold uppercase tracking-wide text-content-4">{t("settings.editor")}</h3>
        <div>
          <SettingsRow label={t("settings.fontSize")} htmlFor="settings-font-size">
            <input
              id="settings-font-size"
              type="number"
              min={10}
              max={28}
              value={settings.fontSize}
              onChange={(event) => onChange("fontSize", parseInt(event.target.value) || 14)}
              className={numberInputClass}
            />
          </SettingsRow>
          <SettingsRow label={t("settings.tabSize")} htmlFor="settings-tab-size">
            <input
              id="settings-tab-size"
              type="number"
              min={2}
              max={8}
              value={settings.tabSize}
              onChange={(event) => onChange("tabSize", parseInt(event.target.value) || 4)}
              className={numberInputClass}
            />
          </SettingsRow>
          <SettingsRow label={t("settings.wordWrap")} htmlFor="settings-word-wrap">
            <input
              id="settings-word-wrap"
              type="checkbox"
              checked={settings.wordWrap}
              onChange={(event) => onChange("wordWrap", event.target.checked)}
              className={toggleClass}
            />
          </SettingsRow>
          <SettingsRow label={t("settings.minimap")} htmlFor="settings-minimap">
            <input
              id="settings-minimap"
              type="checkbox"
              checked={settings.minimap}
              onChange={(event) => onChange("minimap", event.target.checked)}
              className={toggleClass}
            />
          </SettingsRow>
        </div>
      </section>
      <section>
        <h3 className="mb-2 text-xs font-semibold uppercase tracking-wide text-content-4">{t("settings.interface")}</h3>
        <SettingsRow label={t("settings.language")} htmlFor="settings-language">
          <select
            id="settings-language"
            value={settings.language}
            onChange={(event) => {
              const language = event.target.value as "zh-CN" | "en-US";
              onChange("language", language);
              void changeLanguage(language);
            }}
            className="w-40 rounded-md border border-border-1 bg-base px-3 py-1.5 text-sm text-content-1 outline-none transition-colors focus:border-primary"
          >
            <option value="zh-CN">{t("settings.langZhCN")}</option>
            <option value="en-US">{t("settings.langEnUS")}</option>
          </select>
        </SettingsRow>
      </section>
    </div>
  );
}
