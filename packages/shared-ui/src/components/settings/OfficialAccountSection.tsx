import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

/** 网关 `/v1/activation` 响应（与 core `activation::GatewayActivation` 字段一致）。 */
export interface GatewayActivation {
  activated: boolean;
  /** 用户等级中文名；旧网关未回传时缺失，前端回退"试用中"。 */
  tier?: string | null;
  daily_limit: number;
  used_today: number;
  remaining_today: number;
  /** 无限额度模式；旧网关缺失时视为 false。 */
  unlimited?: boolean;
  trial_ends_at: string | null;
}

/** 网关 `/v1/qrcode` 响应（SVG 供 data URL 内联 + 原始 URL）。 */
export interface GatewayQrCode {
  qr_svg: string;
  url: string;
}

/** 传输层接口：WebUI 用 serve `/api/gateway/*`、Desktop 用 Tauri invoke。 */
export interface GatewayTransport {
  fetchQrCode(): Promise<GatewayQrCode>;
  fetchActivation(): Promise<GatewayActivation>;
}

interface OfficialAccountSectionProps {
  transport: GatewayTransport;
  /** 轮询间隔；默认 3000ms，测试传长间隔避免计时假阳性。 */
  pollIntervalMs?: number;
}

/**
 * 公众号激活面板（desktop/webui 设置页共用）。
 *
 * 未关注时展示带参二维码（scene = 本机设备 ID），扫码关注并绑定后
 * 自动切换为额度信息卡；已激活时轮询实时刷新剩余额度。网络失败静默
 * 重试，不打断面板。
 */
export function OfficialAccountSection({
  transport,
  pollIntervalMs = 3000,
}: OfficialAccountSectionProps) {
  const { t } = useTranslation();
  const [qrSvg, setQrSvg] = useState<string | null>(null);
  const [qrError, setQrError] = useState<string | null>(null);
  const [qrLoading, setQrLoading] = useState(false);
  const [activation, setActivation] = useState<GatewayActivation | null>(null);

  const loadQr = useCallback(async () => {
    setQrLoading(true);
    setQrError(null);
    try {
      const dto = await transport.fetchQrCode();
      setQrSvg(dto.qr_svg);
    } catch (error) {
      setQrError(typeof error === "string" ? error : String(error));
    } finally {
      setQrLoading(false);
    }
  }, [transport]);

  useEffect(() => {
    void loadQr();
    let alive = true;
    const poll = async () => {
      try {
        const dto = await transport.fetchActivation();
        if (alive) setActivation(dto);
      } catch {
        // 轮询失败静默重试（网络抖动/网关暂不可达），不打断面板
      }
    };
    void poll();
    const timer = setInterval(() => void poll(), pollIntervalMs);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  }, [loadQr, transport, pollIntervalMs]);

  const qrDataUrl = qrSvg ? `data:image/svg+xml;utf8,${encodeURIComponent(qrSvg)}` : null;
  const remainingText = activation?.unlimited
    ? "∞"
    : `${activation?.remaining_today ?? 0} / ${activation?.daily_limit ?? 0}`;

  return (
    <section className="border-t border-border pt-4" aria-label={t("officialAccount.title")}>
      <h4 className="text-xs font-semibold uppercase tracking-wide text-muted">
        {t("officialAccount.title")}
      </h4>

      {activation?.activated ? (
        <dl className="mt-2 space-y-1.5 text-xs text-content" role="status">
          <div className="flex justify-between gap-3">
            <dt className="text-muted">{t("officialAccount.tier")}</dt>
            <dd className="font-semibold">{activation.tier ?? t("officialAccount.trial")}</dd>
          </div>
          {activation.trial_ends_at && (
            <div className="flex justify-between gap-3">
              <dt className="text-muted">{t("officialAccount.validUntil")}</dt>
              <dd className="font-semibold tabular-nums">
                {activation.trial_ends_at.slice(0, 10)}
              </dd>
            </div>
          )}
          <div className="flex justify-between gap-3">
            <dt className="text-muted">{t("officialAccount.remaining")}</dt>
            <dd className="font-semibold tabular-nums">{remainingText}</dd>
          </div>
          <div className="flex justify-between gap-3">
            <dt className="text-muted">{t("officialAccount.used")}</dt>
            <dd className="tabular-nums">{activation.used_today}</dd>
          </div>
        </dl>
      ) : qrLoading ? (
        <p className="mt-3 text-xs text-muted" role="status">
          {t("officialAccount.qrLoading")}
        </p>
      ) : qrError ? (
        <div className="mt-3 flex flex-col items-start gap-1.5" role="alert">
          <p className="text-xs text-content">{qrError}</p>
          <button
            type="button"
            onClick={() => void loadQr()}
            className="rounded border border-border px-2 py-1 text-xs text-content hover:bg-surface-2"
          >
            {t("officialAccount.retry")}
          </button>
        </div>
      ) : qrDataUrl ? (
        <div className="mt-3 flex flex-col items-center">
          <img
            src={qrDataUrl}
            alt={t("officialAccount.qrAlt")}
            className="h-48 w-48 rounded border border-border bg-white p-2"
          />
          <p className="mt-2 text-center text-xs leading-5 text-muted">
            {t("officialAccount.scanHint")}
            <br />
            {t("officialAccount.scanHintAuto")}
          </p>
        </div>
      ) : null}
    </section>
  );
}
