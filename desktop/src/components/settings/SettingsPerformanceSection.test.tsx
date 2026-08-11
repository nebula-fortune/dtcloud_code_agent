import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { clearPerformanceMetrics, recordPerformanceMetric } from "@dtcloud/shared-ui/lib/performanceMetrics";
import { SettingsPerformanceSection } from "./SettingsPerformanceSection";

afterEach(clearPerformanceMetrics);

describe("SettingsPerformanceSection", () => {
  it("updates live measurements and clears local samples", () => {
    render(<SettingsPerformanceSection />);
    expect(screen.getByText("settings.performance.empty")).toBeInTheDocument();

    act(() => {
      recordPerformanceMetric("chat.first_token_ms", 80, { surface: "desktop" });
      recordPerformanceMetric("chat.first_token_ms", 160, { surface: "desktop" });
    });

    expect(screen.getByText("settings.performance.metricFirstToken")).toBeInTheDocument();
    expect(screen.getByText("160 ms")).toBeInTheDocument();
    expect(screen.getByText("settings.performance.percentiles")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "settings.performance.clear" }));
    expect(screen.getByText("settings.performance.empty")).toBeInTheDocument();
  });
});
