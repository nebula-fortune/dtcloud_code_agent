import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ResourcePanel } from "./ResourcePanel";
import type { ResourceSnapshot } from "../../lib/resourceStats";

const resourceStats = vi.hoisted(() => vi.fn());

// importOriginal：面板还从 ../../lib/tauri 取其它导出（类型与守卫）。
vi.mock("../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/tauri")>()),
  tauriResourceStats: () => resourceStats(),
}));

const appSnapshot = (cpuSecs: number): ResourceSnapshot => ({
  source: "app",
  running: true,
  pid: 4242,
  uptime_secs: 3720,
  draining: null,
  sessions: null,
  resources: {
    rss_bytes: 300 * 1024 * 1024,
    peak_rss_bytes: 512 * 1024 * 1024,
    cpu_secs: cpuSecs,
    threads: 17,
    cpu_cores: 4,
  },
});

const PROCESS_ROW = "resources.sourceApp · PID 4242";
const POLL_MS = 30;

// 真实定时器 + 可平移的 Date.now()：Testing Library 的 findBy* 自己也靠定时器
// 轮询，配假定时器会互相卡死；而 CPU 占用取决于两次采样的墙钟差，所以时钟
// 跟着真实时间走，测试只负责整体前移。
const realNow = Date.now.bind(Date);
let clockOffset = 0;

const renderPanel = () => render(<ResourcePanel pollIntervalMs={POLL_MS} />);
const flush = (ms: number) =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, ms));
  });

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

describe("ResourcePanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    clockOffset = 0;
    vi.spyOn(Date, "now").mockImplementation(() => realNow() + clockOffset);
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("shows this app's process in in-process mode and derives CPU between polls", async () => {
    // 第二份采样攥在测试手里：先把时钟前移 3 秒再放行，CPU 的墙钟差才是确定的；
    // 之后的请求一直挂着，面板状态不会再被轮询改写。
    const second = deferred<ResourceSnapshot>();
    const never = deferred<ResourceSnapshot>();
    resourceStats
      .mockResolvedValueOnce(appSnapshot(10))
      .mockImplementationOnce(() => second.promise)
      .mockImplementation(() => never.promise);
    renderPanel();

    expect(await screen.findByText(PROCESS_ROW)).toBeInTheDocument();
    expect(screen.getByText("300 MB · resources.peak")).toBeInTheDocument();
    expect(screen.getByText("1h 2m")).toBeInTheDocument();
    expect(screen.getByText("17")).toBeInTheDocument();
    // 首次采样没有可比较的前一份：CPU 是唯一的「—」。
    expect(screen.getAllByText("—")).toHaveLength(1);

    // 0.3 CPU 秒 / 3 秒 / 4 核 = 2.5%（墙钟差还含几十毫秒的真实耗时）。
    clockOffset += 3000;
    await act(async () => {
      second.resolve(appSnapshot(10.3));
    });
    expect(await screen.findByText(/^2\.\d%$/)).toBeInTheDocument();
    expect(screen.queryByText("—")).not.toBeInTheDocument();
  });

  it("shows the daemon's session pool in shared mode", async () => {
    resourceStats.mockResolvedValue({
      source: "daemon",
      running: true,
      pid: 777,
      uptime_secs: 90,
      draining: false,
      resources: { rss_bytes: null, peak_rss_bytes: null, cpu_secs: null, threads: null, cpu_cores: 8 },
      sessions: { total: 3, busy: 1, idle: 2, max: 32 },
    } satisfies ResourceSnapshot);
    renderPanel();

    expect(await screen.findByText("resources.sourceDaemon · PID 777")).toBeInTheDocument();
    expect(screen.getByText("1m 30s")).toBeInTheDocument();
    // 旧版 daemon 没有 resources 块时各项如实显示为「—」，而不是 0。
    expect(screen.getAllByText("—")).toHaveLength(3);
    expect(screen.getByText("3 / 32 · resources.sessionsBusy")).toBeInTheDocument();
  });

  it("says so when the shared daemon is not running", async () => {
    resourceStats.mockResolvedValue({
      source: "daemon",
      running: false,
      pid: null,
      uptime_secs: null,
      draining: null,
      resources: null,
      sessions: null,
    } satisfies ResourceSnapshot);
    renderPanel();

    expect(await screen.findByText("resources.daemonOff")).toBeInTheDocument();
    // 面板唯一的后端调用就是取数；没有任何「启动」入口。
    expect(screen.queryByRole("button", { name: /start/i })).not.toBeInTheDocument();
  });

  it("treats a null payload (unknown command in browser/e2e mocks) as unavailable", async () => {
    resourceStats.mockResolvedValue(null);
    renderPanel();

    expect(await screen.findByRole("alert")).toHaveTextContent("resource stats unavailable");
  });

  it("surfaces failures and lets the user retry", async () => {
    resourceStats.mockRejectedValue(new Error("IPC unreachable"));
    renderPanel();
    expect(await screen.findByRole("alert")).toHaveTextContent("IPC unreachable");

    resourceStats.mockResolvedValue(appSnapshot(1));
    fireEvent.click(screen.getByRole("button", { name: "resources.refresh" }));
    expect(await screen.findByText(PROCESS_ROW)).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("stops polling when the panel unmounts", async () => {
    resourceStats.mockResolvedValue(appSnapshot(1));
    const { unmount } = renderPanel();
    expect(await screen.findByText(PROCESS_ROW)).toBeInTheDocument();

    unmount();
    const calls = resourceStats.mock.calls.length;
    await flush(POLL_MS * 6);
    expect(resourceStats.mock.calls.length).toBe(calls);
  });
});
