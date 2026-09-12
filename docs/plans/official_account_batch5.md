# 工具能力升级排期（Batch 5）：公众号关注激活（免费通道配额绑定）

> 建立日期：2026-09-12
> 背景：Batch 4 之后的 PR #85 已内置 DT-AI-Free 免费通道（零配置可用）。
> 本轮补齐它的配额激活闭环——参考 dtcloud_work_buddy 的公众号激活链路
> （`desktop/src-tauri/src/activation.rs` + `OfficialAccountSection.tsx`）移植：
> 网关按设备限额，用户扫码关注公众号把微信身份绑到本机 device_id，
> 解锁/提升每日额度。
> 网关接口契约（dt-ai-gateway openapi）：
> - `GET /v1/qrcode?device_id=` → `{"url": "..."}`（带参二维码，应用自行渲染）
> - `GET /v1/activation?device_id=` → 激活状态 + 今日额度
> 原则：v1 只做"关注绑定"主链路（QR + 激活状态轮询）；profile 资料表单、
> redeem 兑换码留待真实使用反馈后开档。

## 排期总览

| 阶段 | 主题 | 预估 | 风险 | 门禁 |
|---|---|---|---|---|
| E1 | 设备身份 + provider 请求头透传 | 0.5 天 | 低 | quality:quick |
| E2 | 激活客户端（core）+ serve/Tauri 端点 | 1 天 | 低（纯新增） | quality:quick |
| E3 | shared-ui 公众号面板 + 双端接入 + i18n | 1 天 | 中（跨端协议） | quality:quick |

## E1：设备身份 + 请求头透传

- `config/src/device.rs`（移植 work_buddy device.rs，路径改
  `~/.dtcloud-code/device-id`）：UUID 首次生成持久化 + 设备名
  （config `device_name` > 主机名兜底）。读写失败返回 None 不阻塞启动。
- `free_gateway.rs` 的 `builtin_free_provider` 注入 `extra["device_id"]` /
  `extra["device_name"]`（仅内置通道注入——普通 provider 的 extra 不动）。
- `provider-openai`：`from_config` 读 extra 两字段，chat 请求（stream +
  complete 两处）加 `x-device-id` / `x-device-name` 头。与 work_buddy
  同一手法：provider 无条件读 extra，是否注入由 config 层控制。

## E2：激活客户端与端点

- `core/src/activation.rs`：
  - `GatewayActivationDto`（activated/tier/daily_limit/used_today/
    remaining_today/unlimited/trial_ends_at/tokens_today，全字段带默认，
    旧网关兼容）+ `QrUrlDto`；
  - `fetch_qrcode(base_url, device_id)` / `fetch_activation(base_url,
    device_id)`：GET + 10s 超时 + 非 2xx 读 body 拼中文错误；
  - `render_qr_svg(url)`（qrcode 0.14，SVG 供前端 data URL 内联）；
  - 单测：DTO 三形态解析（未激活/激活/旧网关缺字段）、URL 拼接、SVG
    渲染冒烟——不发真网络。
- serve：`GET /api/gateway/qrcode` + `GET /api/gateway/activation`
  （复用 webui cookie 认证中间件）。
- desktop src-tauri：`fetch_gateway_qrcode` / `fetch_gateway_activation`
  两个 command 透传调 core。

## E3：前端面板

- `packages/shared-ui/src/components/settings/OfficialAccountSection.tsx`：
  传输层无关——组件接 `loadQr` / `loadActivation` 两个 props（返回
  Promise），WebUI 用 serve API 实现，Desktop 用 Tauri invoke 实现。
  未关注 → 二维码 + 引导文案；已关注 → 额度信息卡（等级/有效期/今日
  剩余/已用）。3s 轮询，绑定后自动切换，网络失败静默重试。
- 接入两端设置面板（WebUI SettingsPanel + Desktop SettingsPanel），
  zh-CN / en-US 双语文案同步。
- 组件测试：未激活/已激活/加载失败三态渲染 + 轮询清理。

## 明确不做（本轮）

- **profile 资料表单 + redeem 兑换码**：增值功能，等关注绑定主链路
  跑通后的真实反馈。
- **CLI/TUI 内的激活入口**：扫码是 GUI 场景，CLI 用户看 CHANGELOG 提示
  用 WebUI/Desktop 激活（激活按设备生效，与入口无关）。
- **device_id 与 work_buddy 共享**：两产品各自独立 device（各一份额度、
  各自扫码绑定），避免跨产品目录耦合；网关侧一个 openid 可绑多设备。
