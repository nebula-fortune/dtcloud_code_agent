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
    expect(screen.getByText("平均 150 ms")).toBeInTheDocument();
    expect(screen.getByText("2 个样本")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "清除" }));
    expect(screen.getByText("暂无性能样本")).toBeInTheDocument();
  });
});
