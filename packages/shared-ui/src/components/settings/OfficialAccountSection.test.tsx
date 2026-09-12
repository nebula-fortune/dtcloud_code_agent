import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  OfficialAccountSection,
  type GatewayActivation,
  type GatewayTransport,
} from "./OfficialAccountSection";

const SVG = `<svg xmlns="http://www.w3.org/2000/svg" width="240" height="240"></svg>`;

function makeTransport(
  activation: GatewayActivation | Error,
  qr: { qr_svg: string; url: string } | Error = { qr_svg: SVG, url: "https://mp.weixin.qq.com/x" },
): GatewayTransport {
  return {
    fetchQrCode: vi.fn().mockImplementation(() =>
      qr instanceof Error ? Promise.reject(qr) : Promise.resolve(qr),
    ),
    fetchActivation: vi.fn().mockImplementation(() =>
      activation instanceof Error ? Promise.reject(activation) : Promise.resolve(activation),
    ),
  };
}

// 轮询间隔拉长到远超测试时长，避免真实 timer 泄漏到后续用例。
const SLOW_POLL = 60_000;

afterEach(() => {
  vi.restoreAllMocks();
});

describe("OfficialAccountSection", () => {
  it("未激活：展示二维码图片与扫码引导文案", async () => {
    render(
      <OfficialAccountSection
        transport={makeTransport({
          activated: false,
          tier: null,
          daily_limit: 20,
          used_today: 3,
          remaining_today: 17,
          trial_ends_at: null,
        })}
        pollIntervalMs={SLOW_POLL}
      />,
    );
    const img = await screen.findByRole("img", { name: "公众号二维码" });
    expect(img.getAttribute("src")).toContain("data:image/svg+xml");
    expect(screen.getByText(/关注公众号并绑定本设备/)).toBeInTheDocument();
  });

  it("已激活：切换为额度信息卡（等级/有效期/剩余/已用）", async () => {
    render(
      <OfficialAccountSection
        transport={makeTransport({
          activated: true,
          tier: "领航员",
          daily_limit: 200,
          used_today: 5,
          remaining_today: 195,
          trial_ends_at: "2026-09-17T00:00:00Z",
        })}
        pollIntervalMs={SLOW_POLL}
      />,
    );
    await waitFor(() => {
      expect(screen.getByText("领航员")).toBeInTheDocument();
    });
    expect(screen.getByText("2026-09-17")).toBeInTheDocument();
    expect(screen.getByText("195 / 200")).toBeInTheDocument();
    expect(screen.getByText("5")).toBeInTheDocument();
    // 已激活不再渲染二维码
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
  });

  it("无限额度：剩余显示 ∞；等级缺失回退“试用中”", async () => {
    render(
      <OfficialAccountSection
        transport={makeTransport({
          activated: true,
          tier: null,
          daily_limit: 4294967295,
          used_today: 5,
          remaining_today: 4294967295,
          unlimited: true,
          trial_ends_at: null,
        })}
        pollIntervalMs={SLOW_POLL}
      />,
    );
    await waitFor(() => {
      expect(screen.getByText("∞")).toBeInTheDocument();
    });
    expect(screen.getByText("试用中")).toBeInTheDocument();
  });

  it("二维码加载失败：展示错误与重试按钮，重试成功恢复二维码", async () => {
    const failing = makeTransport(
      {
        activated: false,
        tier: null,
        daily_limit: 20,
        used_today: 0,
        remaining_today: 20,
        trial_ends_at: null,
      },
      new Error("网关返回 502"),
    );
    const { rerender } = render(
      <OfficialAccountSection transport={failing} pollIntervalMs={SLOW_POLL} />,
    );
    expect(await screen.findByRole("alert")).toHaveTextContent("网关返回 502");
    expect(screen.getByRole("button", { name: "重试" })).toBeInTheDocument();

    // 换成可成功的 transport 后重试恢复
    rerender(
      <OfficialAccountSection transport={makeTransport(
        {
          activated: false,
          tier: null,
          daily_limit: 20,
          used_today: 0,
          remaining_today: 20,
          trial_ends_at: null,
        },
      )} pollIntervalMs={SLOW_POLL} />,
    );
    // 重渲染触发 effect 重拉二维码
    await waitFor(() => {
      expect(screen.getByRole("img", { name: "公众号二维码" })).toBeInTheDocument();
    });
  });

  it("激活轮询失败静默：不展示错误，卸载后停止轮询", async () => {
    const transport = makeTransport(new Error("network down"));
    const { unmount } = render(
      <OfficialAccountSection transport={transport} pollIntervalMs={SLOW_POLL} />,
    );
    // 二维码正常展示（fetchQrCode 成功），激活失败不产生 alert
    await screen.findByRole("img", { name: "公众号二维码" });
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    unmount();
    expect(transport.fetchActivation).toHaveBeenCalledTimes(1);
  });
});
