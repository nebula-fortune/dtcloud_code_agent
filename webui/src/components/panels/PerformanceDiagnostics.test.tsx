import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { clearPerformanceMetrics, recordPerformanceMetric } from "@dtcloud/shared-ui/lib/performanceMetrics";
import { PerformanceDiagnostics } from "./PerformanceDiagnostics";

afterEach(clearPerformanceMetrics);

describe("PerformanceDiagnostics", () => {
  it("updates from live measurements and clears the local history", () => {
    render(<PerformanceDiagnostics />);
    expect(screen.getByText("暂无性能样本")).toBeInTheDocument();

    act(() => {
      recordPerformanceMetric("chat.first_token_ms", 120);
      recordPerformanceMetric("chat.first_token_ms", 180);
    });
    expect(screen.getByText("首个 Token")).toBeInTheDocument();
    expect(screen.getByText("180 ms")).toBeInTheDocument();
    expect(screen.getByText("P50 120 ms · P95 180 ms")).toBeInTheDocument();
    expect(screen.getByText("2 个样本")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "清除" }));
    expect(screen.getByText("暂无性能样本")).toBeInTheDocument();
  });

  it("renders counters without a duration unit", () => {
    recordPerformanceMetric("session.reconnect_attempt", 2, undefined, "count");
    render(<PerformanceDiagnostics />);
    expect(screen.getByText("连接重试")).toBeInTheDocument();
    expect(screen.getByText("2 次")).toBeInTheDocument();
    expect(screen.queryByText("2 ms")).not.toBeInTheDocument();
  });
});
