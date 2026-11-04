import type { ModelTransport } from "@dtcloud/shared-ui/components/settings/SettingsModelSection";
import { tauriGetModelConfig, tauriSetModelConfig, tauriSwitchModel } from "./tauri";

/** 桌面端模型配置 transport：Tauri 命令 → shared ModelTransport。
 *  HTTP 端(webui)的对照实现在 webui/src/lib/panelApi.ts 的 httpModelTransport。 */
export const tauriModelTransport: ModelTransport = {
  getConfig: () => tauriGetModelConfig(),
  setConfig: (config) => tauriSetModelConfig(config),
  switchModel: (name) => tauriSwitchModel(name),
};
