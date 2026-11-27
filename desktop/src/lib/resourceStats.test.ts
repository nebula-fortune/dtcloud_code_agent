import { describe, expect, it } from "vitest";
import {
  cpuPercentBetween,
  formatBytes,
  formatUptime,
  type ResourceSample,
} from "./resourceStats";

const sample = (cpuSecs: number | null, sampledAtMs: number, cores = 4): ResourceSample => ({
  sampledAtMs,
  snapshot: {
    source: "app",
    running: true,
    pid: 1,
    uptime_secs: 1,
    draining: null,
    sessions: null,
    resources: {
      rss_bytes: 1,
      peak_rss_bytes: 1,
      cpu_secs: cpuSecs,
      threads: 1,
      cpu_cores: cores,
    },
  },
});

describe("resourceStats", () => {
  it("derives CPU as a share of the whole machine between two samples", () => {
    // 0.3 CPU 秒 / 3 秒 / 4 核 = 2.5%。
    expect(cpuPercentBetween(sample(10, 0), sample(10.3, 3000))).toBeCloseTo(2.5, 10);
    // 单核跑满只占 4 核机器的 25%；超过 100% 与低于 0% 都被夹住。
    expect(cpuPercentBetween(sample(10, 0), sample(11, 1000))).toBeCloseTo(25, 10);
    expect(cpuPercentBetween(sample(10, 0), sample(16, 1000))).toBe(100);
    expect(cpuPercentBetween(sample(10, 0), sample(9, 1000))).toBe(0);
  });

  it("returns no CPU value without a usable pair of samples", () => {
    expect(cpuPercentBetween(null, sample(10, 0))).toBeNull(); // 首次采样
    expect(cpuPercentBetween(undefined, undefined)).toBeNull();
    expect(cpuPercentBetween(sample(null, 0), sample(10, 1000))).toBeNull();
    expect(cpuPercentBetween(sample(10, 1000), sample(11, 1000))).toBeNull(); // 时间没推进
    expect(cpuPercentBetween(sample(10, 0, 0), sample(11, 1000, 0))).toBeNull();
  });

  it("formats bytes and uptime with locale-neutral units, and gaps as a dash", () => {
    expect(formatBytes(null)).toBe("—");
    expect(formatBytes(-1)).toBe("—");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1536)).toBe("1.5 kB");
    expect(formatBytes(300 * 1024 * 1024)).toBe("300 MB");
    expect(formatBytes(1.5 * 1024 ** 3)).toBe("1.5 GB");
    expect(formatBytes(1024 ** 4)).toBe("1.0 TB");

    expect(formatUptime(null)).toBe("—");
    expect(formatUptime(45)).toBe("45s");
    expect(formatUptime(3 * 60 + 5)).toBe("3m 5s");
    expect(formatUptime(3 * 3600 + 12 * 60)).toBe("3h 12m");
    expect(formatUptime(2 * 86400 + 3 * 3600)).toBe("2d 3h");
  });
});
