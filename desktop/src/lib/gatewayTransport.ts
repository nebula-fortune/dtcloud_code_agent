import {
  tauriFetchGatewayActivation,
  tauriFetchGatewayQrcode,
} from "./tauri";
import type { GatewayTransport } from "@dtcloud/shared-ui/components/settings/OfficialAccountSection";

// 公众号激活传输层：与 WebUI 的 httpGatewayTransport 一一对应，
// 共享 OfficialAccountSection 经 transport 注入复用（命令注册于
// desktop/src-tauri/src/commands/activation.rs）。
export const tauriGatewayTransport: GatewayTransport = {
  fetchQrCode: () => tauriFetchGatewayQrcode(),
  fetchActivation: () => tauriFetchGatewayActivation(),
};
